//! Infrastructure components declared by `main` and received by `build_app`.
//!
//! `main` declares what the service uses, and [`crate::run`] builds and validates it before
//! calling the factory. [`Resources`] only offers what was declared: using anything undeclared
//! does not compile. See [`guides::components`](crate::guides::components).
//!
//! ```no_run
//! use wernyx::components::{Auth, Components, Cursors, Database, Resources};
//! # async fn build_app(_: Resources<Database, Cursors, Auth>) -> anyhow::Result<wernyx::Application> { todo!() }
//!
//! # async fn main_() -> Result<(), wernyx::Error> {
//! wernyx::run(Components::new().database().cursors().auth(), build_app).await
//! # }
//! ```
//!
//! Each component is configured from environment variables (`database()`, `cursors()`) or from
//! code (`database_with(...)`, `cursors_with(...)`), for example with secrets read at
//! startup. [`Components::tracing_layer`] adds `tracing` layers to the core's own.

use std::{
    marker::PhantomData,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use deadpool_postgres::Pool;
use tracing_subscriber::{Layer, Registry};

#[cfg(feature = "auth-jwt")]
use crate::auth::providers::jwt::JwtProvider;
use crate::{
    auth::{AuthService, UserResolver},
    configuration::{AuthConfiguration, required},
    database::DatabaseConfig,
    error::ConfigError,
    pagination::CursorSigner,
};

/// Components declared by `main`. Each method adds one and changes the type; declaring the
/// same one twice does not compile.
pub struct Components<D = (), C = (), A = (), M = ()> {
    sources: Sources,
    tracing_layers: Vec<TracingLayer>,
    marker: Declared<D, C, A, M>,
}

/// The components are built in [`crate::run`]; the type only records which were declared.
type Declared<D, C, A, M> = PhantomData<fn() -> (D, C, A, M)>;

/// `tracing` layer added by the application.
pub(crate) type TracingLayer = Box<dyn Layer<Registry> + Send + Sync + 'static>;

impl Components {
    /// No components: the service does not read `DATABASE_URL`, `CURSOR_HMAC_KEY` or
    /// `AUTH_PROVIDER` and connects to nothing.
    pub fn new() -> Self {
        Self {
            sources: Sources::default(),
            tracing_layers: Vec::new(),
            marker: PhantomData,
        }
    }
}

impl<D, C, A, M> Components<D, C, A, M> {
    fn declare<D2, C2, A2, M2>(self) -> Components<D2, C2, A2, M2> {
        Components {
            sources: self.sources,
            tracing_layers: self.tracing_layers,
            marker: PhantomData,
        }
    }

    /// Adds a layer to the `tracing` subscriber installed by [`crate::run`], alongside the
    /// core's logs (format, `RUST_LOG` and per-request fields are kept). Useful for sending
    /// errors to an external service or exporting traces; may be called several times.
    ///
    /// The `RUST_LOG` filter applies to every layer; a layer can add its own with
    /// [`Layer::with_filter`]. Layers receive the same events and spans as the logs: they
    /// must not add headers, tokens, bodies or personal data. If the application installed
    /// its own global subscriber earlier, that one is kept and these layers are not used.
    ///
    /// ```no_run
    /// use wernyx::tracing_subscriber::{Layer, filter::LevelFilter, layer::Identity};
    /// # async fn build_app(_: wernyx::Resources) -> anyhow::Result<wernyx::Application> { todo!() }
    /// # async fn main_() -> Result<(), wernyx::Error> {
    /// // For example, `sentry_tracing::layer()` or `tracing_opentelemetry::layer()`.
    /// let errors_only = Identity::new().with_filter(LevelFilter::ERROR);
    /// wernyx::run(wernyx::Components::new().tracing_layer(errors_only), build_app).await
    /// # }
    /// ```
    pub fn tracing_layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Registry> + Send + Sync + 'static,
    {
        self.tracing_layers.push(Box::new(layer));
        self
    }

    pub(crate) fn into_parts(self) -> (Sources, Vec<TracingLayer>) {
        (self.sources, self.tracing_layers)
    }
}

impl Default for Components {
    fn default() -> Self {
        Self::new()
    }
}

impl<C, A, M> Components<(), C, A, M> {
    /// PostgreSQL with `DATABASE_URL`, `DATABASE_POOL_MAX_SIZE` and
    /// `DATABASE_POOL_TIMEOUT_SECONDS`: [`Resources::pool`].
    pub fn database(self) -> Components<Database, C, A, M> {
        self.declare()
    }

    /// PostgreSQL configured from code, without reading the database environment variables:
    /// [`Resources::pool`]. Validated at startup like [`Components::database`].
    pub fn database_with(mut self, config: DatabaseConfig) -> Components<Database, C, A, M> {
        self.sources.database = Some(config);
        self.declare()
    }
}

impl<D, A, M> Components<D, (), A, M> {
    /// Pagination cursor signing with `CURSOR_HMAC_KEY`: [`Resources::cursor_signer`].
    pub fn cursors(self) -> Components<D, Cursors, A, M> {
        self.declare()
    }

    /// Cursor signing with a key obtained from code, without reading `CURSOR_HMAC_KEY`:
    /// [`Resources::cursor_signer`]. The key follows the same rules: 32 random bytes,
    /// shared between instances and kept out of the repository and the logs.
    pub fn cursors_with(mut self, signer: CursorSigner) -> Components<D, Cursors, A, M> {
        self.sources.cursors = Some(signer);
        self.declare()
    }
}

impl<D, C> Components<D, C, (), ()> {
    /// Authentication with the `AUTH_PROVIDER` provider: [`Resources::auth_service`].
    ///
    /// To configure authentication from code, do not declare it: build the provider in
    /// `build_app` (for example, `JwtProvider::new(config)`) with `AuthService::new`.
    pub fn auth(self) -> Components<D, C, Auth, ()> {
        self.declare()
    }
}

#[cfg(feature = "mcp")]
impl<D, C> Components<D, C, Auth, ()> {
    /// MCP server at `/mcp` with `MCP_RESOURCE_URL`, authorized with OAuth access tokens
    /// from the same issuer as `.auth()`: [`Resources::mcp`]. See
    /// [`guides::mcp`](crate::guides::mcp).
    pub fn mcp(self) -> Components<D, C, Auth, Mcp> {
        self.declare()
    }
}

/// Built and validated components received by `build_app`.
///
/// It only has methods for what was declared in [`Components`]: `pool()` exists on
/// `Resources<Database, _, _>`, `cursor_signer()` on `Resources<_, Cursors, _>`,
/// `auth_service()` on `Resources<_, _, Auth>` and `mcp()` on `Resources<_, _, Auth, Mcp>`.
pub struct Resources<D = (), C = (), A = (), M = ()> {
    database: D,
    cursors: C,
    auth: A,
    mcp: M,
}

impl<C, A, M> Resources<Database, C, A, M> {
    /// PostgreSQL pool. [`crate::run`] checks the connection before serving, adds the
    /// check to `/health/ready` and closes it on shutdown.
    pub fn pool(&self) -> Pool {
        self.database.usage.mark();
        self.database.pool.clone()
    }
}

impl<D, A, M> Resources<D, Cursors, A, M> {
    /// Cursor signer with the `CURSOR_HMAC_KEY` key.
    pub fn cursor_signer(&self) -> CursorSigner {
        self.cursors.usage.mark();
        self.cursors.signer.clone()
    }
}

impl<D, C, M> Resources<D, C, Auth, M> {
    /// Authentication service with the configured provider and the application's resolver.
    ///
    /// It is passed to the state of the routers that use [`crate::auth::CurrentUser`] or
    /// [`crate::auth::OptionalUser`]. It may fail at startup: the direct verifier
    /// downloads the JWKS here.
    pub async fn auth_service<R: UserResolver>(
        &self,
        resolver: R,
    ) -> Result<AuthService<R::User>, crate::Error> {
        self.auth.usage.mark();
        #[cfg(feature = "auth-jwt")]
        {
            Ok(AuthService::new(self.auth.jwt_provider().await?, resolver))
        }
        #[cfg(not(feature = "auth-jwt"))]
        {
            let _ = resolver;
            match *self.auth.configuration {}
        }
    }
}

#[cfg(feature = "mcp")]
impl<D, C> Resources<D, C, Auth, Mcp> {
    /// MCP server with the application's tools, added with
    /// [`Application::with_mcp`](crate::Application::with_mcp).
    ///
    /// It shares the issuer, the keys and the `resolver` with [`Resources::auth_service`]: an
    /// identity is the same local user in the API and in MCP. Fails at startup if a tool
    /// does not follow the rules of [`crate::mcp::Tool`] or if `MCP_RESOURCE_URL` equals
    /// `AUTH_AUDIENCE`.
    pub async fn mcp<R: UserResolver>(
        &self,
        resolver: R,
        tools: crate::mcp::Tools<R::User>,
    ) -> Result<crate::mcp::McpServer<R::User>, crate::Error> {
        self.mcp.usage.mark();
        crate::mcp::McpServer::from_components(&self.auth, &self.mcp.config, resolver, tools).await
    }
}

impl<D: Component, C: Component, A: Component, M: Component> Resources<D, C, A, M> {
    /// Builds what was declared from the `sources` configuration or, if absent, the environment.
    pub(crate) fn build(context: &Context, mut sources: Sources) -> Result<Self, ConfigError> {
        Ok(Self {
            database: D::build(context, &mut sources)?,
            cursors: C::build(context, &mut sources)?,
            auth: A::build(context, &mut sources)?,
            mcp: M::build(context, &mut sources)?,
        })
    }

    /// Copy that shares the usage record, to check it after `build_app`.
    pub(crate) fn observer(&self) -> Self {
        Self {
            database: self.database.clone(),
            cursors: self.cursors.clone(),
            auth: self.auth.clone(),
            mcp: self.mcp.clone(),
        }
    }

    pub(crate) fn names(&self) -> Vec<&'static str> {
        [
            self.database.name(),
            self.cursors.name(),
            self.auth.name(),
            self.mcp.name(),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Names of the declared components that `build_app` did not request.
    pub(crate) fn unused(&self) -> Vec<&'static str> {
        [
            (self.database.name(), self.database.used()),
            (self.cursors.name(), self.cursors.used()),
            (self.auth.name(), self.auth.used()),
            (self.mcp.name(), self.mcp.used()),
        ]
        .into_iter()
        .filter_map(|(name, used)| name.filter(|_| !used))
        .collect()
    }

    pub(crate) fn database_pool(&self) -> Option<Pool> {
        self.database.pool().cloned()
    }
}

/// PostgreSQL; see [`Components::database`] and [`Components::database_with`].
#[derive(Clone)]
pub struct Database {
    pool: Pool,
    usage: Usage,
}

/// Cursor signing; see [`Components::cursors`] and [`Components::cursors_with`].
#[derive(Clone)]
pub struct Cursors {
    signer: CursorSigner,
    usage: Usage,
}

/// Authentication with `AUTH_PROVIDER`; see [`Components::auth`].
#[derive(Clone)]
pub struct Auth {
    configuration: Arc<AuthConfiguration>,
    /// Verifier built the first time it is requested: the API and MCP share it, with a
    /// single JWKS download and cache.
    #[cfg(feature = "auth-jwt")]
    provider: Arc<tokio::sync::OnceCell<JwtProvider>>,
    /// Lambda freezes the process between invocations: no background key refresh there.
    #[cfg(feature = "auth-jwt")]
    lambda: bool,
    usage: Usage,
}

impl Auth {
    #[cfg(feature = "auth-jwt")]
    pub(crate) async fn jwt_provider(&self) -> Result<JwtProvider, crate::Error> {
        let AuthConfiguration::Jwt(config) = &*self.configuration;
        self.provider
            .get_or_try_init(|| async {
                let provider = JwtProvider::new(config.clone()).await?;
                if !self.lambda {
                    provider.spawn_key_refresh();
                }
                Ok(provider)
            })
            .await
            .cloned()
    }

    /// Without `auth-jwt` there is no configurable provider: the empty `match` proves it.
    #[cfg(all(feature = "mcp", not(feature = "auth-jwt")))]
    pub(crate) fn configuration(&self) -> &AuthConfiguration {
        &self.configuration
    }
}

/// MCP server with `MCP_RESOURCE_URL`; see [`Components::mcp`].
#[cfg(feature = "mcp")]
#[derive(Clone)]
pub struct Mcp {
    config: Arc<crate::mcp::McpConfig>,
    usage: Usage,
}

/// Component that can be declared in [`Components`]: [`Database`], [`Cursors`], [`Auth`],
/// `Mcp` (feature `mcp`) or `()` (not declared). Sealed: it cannot be implemented outside
/// `wernyx`.
pub trait Component: private::Build {}

impl Component for () {}
impl Component for Database {}
impl Component for Cursors {}
impl Component for Auth {}
#[cfg(feature = "mcp")]
impl Component for Mcp {}

pub(crate) use private::{Context, Sources};

mod private {
    use deadpool_postgres::Pool;

    use crate::{database::DatabaseConfig, error::ConfigError, pagination::CursorSigner};

    /// Configuration given from code; whatever is missing is read from the environment.
    #[derive(Default)]
    pub struct Sources {
        pub(crate) database: Option<DatabaseConfig>,
        pub(crate) cursors: Option<CursorSigner>,
        /// `AUTH_AUDIENCE` of the API tokens, which `Mcp` (declared after `Auth`) checks
        /// differs from its resource before accessing the network.
        #[cfg(all(feature = "mcp", feature = "auth-jwt"))]
        pub(crate) api_audience: Option<String>,
    }

    /// Startup data the components need. The module is private: it cannot be named outside
    /// the crate.
    pub struct Context {
        /// Whether the selected runtime is Lambda.
        pub(crate) lambda: bool,
    }

    pub trait Build: Sized + Clone + Send + Sync + 'static {
        /// Validates the configuration from `sources` or the environment without network access.
        fn build(context: &Context, sources: &mut Sources) -> Result<Self, ConfigError>;
        /// Name in the startup log; `None` if not declared.
        fn name(&self) -> Option<&'static str>;
        /// Whether `build_app` requested it.
        fn used(&self) -> bool;
        fn pool(&self) -> Option<&Pool> {
            None
        }
    }
}

impl private::Build for () {
    fn build(_context: &Context, _sources: &mut Sources) -> Result<Self, ConfigError> {
        Ok(())
    }
    fn name(&self) -> Option<&'static str> {
        None
    }
    fn used(&self) -> bool {
        true
    }
}

impl private::Build for Database {
    fn build(context: &Context, sources: &mut Sources) -> Result<Self, ConfigError> {
        let config = match sources.database.take() {
            Some(config) => config,
            None => DatabaseConfig::from_env()?,
        };
        Ok(Self {
            // Creates the pool without connecting: `run` checks the connection after `build_app`.
            pool: config.create_pool(context.lambda)?,
            usage: Usage::default(),
        })
    }
    fn name(&self) -> Option<&'static str> {
        Some("database")
    }
    fn used(&self) -> bool {
        self.usage.get()
    }
    fn pool(&self) -> Option<&Pool> {
        Some(&self.pool)
    }
}

impl private::Build for Cursors {
    fn build(_context: &Context, sources: &mut Sources) -> Result<Self, ConfigError> {
        let signer = match sources.cursors.take() {
            Some(signer) => signer,
            None => CursorSigner::from_base64(&required("CURSOR_HMAC_KEY")?)?,
        };
        Ok(Self {
            signer,
            usage: Usage::default(),
        })
    }
    fn name(&self) -> Option<&'static str> {
        Some("cursors")
    }
    fn used(&self) -> bool {
        self.usage.get()
    }
}

impl private::Build for Auth {
    fn build(_context: &Context, _sources: &mut Sources) -> Result<Self, ConfigError> {
        let configuration = AuthConfiguration::from_env()?;
        #[cfg(all(feature = "mcp", feature = "auth-jwt"))]
        {
            let AuthConfiguration::Jwt(jwt) = &configuration;
            if let crate::auth::providers::jwt::Audience::Aud(audience) = &jwt.audience {
                _sources.api_audience = Some(audience.clone());
            }
        }
        Ok(Self {
            configuration: Arc::new(configuration),
            #[cfg(feature = "auth-jwt")]
            provider: Arc::default(),
            #[cfg(feature = "auth-jwt")]
            lambda: _context.lambda,
            usage: Usage::default(),
        })
    }
    fn name(&self) -> Option<&'static str> {
        Some("auth")
    }
    fn used(&self) -> bool {
        self.usage.get()
    }
}

#[cfg(feature = "mcp")]
impl private::Build for Mcp {
    fn build(_context: &Context, _sources: &mut Sources) -> Result<Self, ConfigError> {
        let config = crate::mcp::McpConfig::from_env()?;
        #[cfg(feature = "auth-jwt")]
        if _sources.api_audience.as_deref() == Some(config.resource.as_str()) {
            return Err(ConfigError::of(
                "MCP_RESOURCE_URL",
                "MCP_RESOURCE_URL and AUTH_AUDIENCE must differ: API and MCP tokens are not \
                 interchangeable",
            ));
        }
        Ok(Self {
            config: Arc::new(config),
            usage: Usage::default(),
        })
    }
    fn name(&self) -> Option<&'static str> {
        Some("mcp")
    }
    fn used(&self) -> bool {
        self.usage.get()
    }
}

/// Shared record of whether `build_app` requested the component.
#[derive(Clone, Default)]
struct Usage(Arc<AtomicBool>);

impl Usage {
    fn mark(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursors() -> Cursors {
        Cursors {
            signer: CursorSigner::from_key([7; 32]),
            usage: Usage::default(),
        }
    }

    #[test]
    fn components_not_declared_are_not_listed_or_reported() {
        let resources = Resources::<(), (), (), ()> {
            database: (),
            cursors: (),
            auth: (),
            mcp: (),
        };
        assert!(resources.names().is_empty());
        assert!(resources.unused().is_empty());
        assert!(resources.database_pool().is_none());
    }

    #[test]
    fn code_configuration_takes_precedence_over_the_environment() {
        // None of these variables exist in the tests: if they were read, `build` would fail.
        let components = Components::new()
            .database_with(
                DatabaseConfig::new("postgres://user:secret@localhost/db").max_connections(3),
            )
            .cursors_with(CursorSigner::from_key([7; 32]));
        let (sources, layers) = components.into_parts();
        assert!(layers.is_empty());
        let resources =
            Resources::<Database, Cursors, ()>::build(&Context { lambda: false }, sources).unwrap();
        assert_eq!(resources.pool().status().max_size, 3);
        assert_eq!(resources.cursor_signer().key(), &[7; 32]);
    }

    #[test]
    fn database_with_uses_the_runtime_default_pool_size() {
        let (sources, _) = Components::new()
            .database_with(DatabaseConfig::new("postgres://user:secret@localhost/db"))
            .into_parts();
        let resources =
            Resources::<Database, (), ()>::build(&Context { lambda: true }, sources).unwrap();
        assert_eq!(
            resources.pool().status().max_size,
            crate::database::DEFAULT_LAMBDA_MAX_CONNECTIONS
        );
    }

    #[test]
    fn tracing_layers_accumulate_in_any_declaration_state() {
        use tracing_subscriber::layer::Identity;
        let (_, layers) = Components::new()
            .tracing_layer(Identity::new())
            .database()
            .tracing_layer(Identity::new())
            .into_parts();
        assert_eq!(layers.len(), 2);
    }

    #[test]
    fn declared_components_report_whether_build_app_used_them() {
        let resources = Resources::<(), Cursors, ()> {
            database: (),
            cursors: cursors(),
            auth: (),
            mcp: (),
        };
        let observer = resources.observer();
        assert_eq!(observer.names(), ["cursors"]);
        assert_eq!(observer.unused(), ["cursors"]);

        let _signer = resources.cursor_signer();
        assert!(
            observer.unused().is_empty(),
            "usage is shared with the copy"
        );
    }
}
