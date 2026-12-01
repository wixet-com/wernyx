//! Componentes de infraestructura que declara el `main` y recibe `build_app`.
//!
//! El `main` declara qué usa el servicio y [`crate::run`] lo construye y valida antes de
//! llamar a la factoría. [`Resources`] solo ofrece lo declarado: usar algo no declarado no
//! compila. Ver [`guides::components`](crate::guides::components).
//!
//! ```no_run
//! use wx_api::components::{Auth, Components, Cursors, Database, Resources};
//! # async fn build_app(_: Resources<Database, Cursors, Auth>) -> anyhow::Result<wx_api::Application> { todo!() }
//!
//! # async fn main_() -> Result<(), wx_api::Error> {
//! wx_api::run(Components::new().database().cursors().auth(), build_app).await
//! # }
//! ```
//!
//! Cada componente se configura con variables de entorno (`database()`, `cursors()`) o desde
//! código (`database_with(...)`, `cursors_with(...)`), por ejemplo con secretos leídos al
//! arrancar. [`Components::tracing_layer`] añade capas de `tracing` a las del core.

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

/// Componentes declarados por el `main`. Cada método añade uno y cambia el tipo; declarar dos
/// veces el mismo no compila.
pub struct Components<D = (), C = (), A = (), M = ()> {
    sources: Sources,
    tracing_layers: Vec<TracingLayer>,
    marker: Declared<D, C, A, M>,
}

/// Los componentes se construyen en [`crate::run`]; el tipo solo indica cuáles se declararon.
type Declared<D, C, A, M> = PhantomData<fn() -> (D, C, A, M)>;

/// Capa de `tracing` añadida por la aplicación.
pub(crate) type TracingLayer = Box<dyn Layer<Registry> + Send + Sync + 'static>;

impl Components {
    /// Ningún componente: el servicio no lee `DATABASE_URL`, `CURSOR_HMAC_KEY` ni
    /// `AUTH_PROVIDER` y no conecta a nada.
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

    /// Añade una capa al subscriber de `tracing` que instala [`crate::run`], junto a los logs
    /// del core (formato, `RUST_LOG` y campos de cada petición se mantienen). Sirve para
    /// enviar errores a un servicio externo o exportar trazas; puede llamarse varias veces.
    ///
    /// El filtro de `RUST_LOG` se aplica a todas las capas; una capa puede añadir el suyo con
    /// [`Layer::with_filter`]. Las capas reciben los mismos eventos y spans que los logs: no
    /// deben añadir cabeceras, tokens, cuerpos ni datos personales. Si la aplicación instaló
    /// antes su propio subscriber global, se respeta el suyo y estas capas no se usan.
    ///
    /// ```no_run
    /// use wx_api::tracing_subscriber::{Layer, filter::LevelFilter, layer::Identity};
    /// # async fn build_app(_: wx_api::Resources) -> anyhow::Result<wx_api::Application> { todo!() }
    /// # async fn main_() -> Result<(), wx_api::Error> {
    /// // Por ejemplo, `sentry_tracing::layer()` o `tracing_opentelemetry::layer()`.
    /// let errors_only = Identity::new().with_filter(LevelFilter::ERROR);
    /// wx_api::run(wx_api::Components::new().tracing_layer(errors_only), build_app).await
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
    /// PostgreSQL con `DATABASE_URL`, `DATABASE_POOL_MAX_SIZE` y
    /// `DATABASE_POOL_TIMEOUT_SECONDS`: [`Resources::pool`].
    pub fn database(self) -> Components<Database, C, A, M> {
        self.declare()
    }

    /// PostgreSQL configurado desde código, sin leer variables de entorno de la base de datos:
    /// [`Resources::pool`]. Se valida al arrancar como [`Components::database`].
    pub fn database_with(mut self, config: DatabaseConfig) -> Components<Database, C, A, M> {
        self.sources.database = Some(config);
        self.declare()
    }
}

impl<D, A, M> Components<D, (), A, M> {
    /// Firma de cursores de paginación con `CURSOR_HMAC_KEY`: [`Resources::cursor_signer`].
    pub fn cursors(self) -> Components<D, Cursors, A, M> {
        self.declare()
    }

    /// Firma de cursores con una clave obtenida desde código, sin leer `CURSOR_HMAC_KEY`:
    /// [`Resources::cursor_signer`]. La clave sigue las mismas reglas: 32 bytes aleatorios,
    /// compartidos entre instancias y fuera del repositorio y los logs.
    pub fn cursors_with(mut self, signer: CursorSigner) -> Components<D, Cursors, A, M> {
        self.sources.cursors = Some(signer);
        self.declare()
    }
}

impl<D, C> Components<D, C, (), ()> {
    /// Autenticación con el provider de `AUTH_PROVIDER`: [`Resources::auth_service`].
    ///
    /// Para configurar la autenticación desde código, no declararla: construir el provider en
    /// `build_app` (por ejemplo, `JwtProvider::new(config)`) con `AuthService::new`.
    pub fn auth(self) -> Components<D, C, Auth, ()> {
        self.declare()
    }
}

#[cfg(feature = "mcp")]
impl<D, C> Components<D, C, Auth, ()> {
    /// Servidor MCP en `/mcp` con `MCP_RESOURCE_URL`, autorizado con los access tokens OAuth
    /// del mismo emisor que `.auth()`: [`Resources::mcp`]. Ver
    /// [`guides::mcp`](crate::guides::mcp).
    pub fn mcp(self) -> Components<D, C, Auth, Mcp> {
        self.declare()
    }
}

/// Componentes ya construidos y validados que recibe `build_app`.
///
/// Solo tiene los métodos de lo declarado en [`Components`]: `pool()` existe en
/// `Resources<Database, _, _>`, `cursor_signer()` en `Resources<_, Cursors, _>`,
/// `auth_service()` en `Resources<_, _, Auth>` y `mcp()` en `Resources<_, _, Auth, Mcp>`.
pub struct Resources<D = (), C = (), A = (), M = ()> {
    database: D,
    cursors: C,
    auth: A,
    mcp: M,
}

impl<C, A, M> Resources<Database, C, A, M> {
    /// Pool de PostgreSQL. [`crate::run`] comprueba la conexión antes de servir, añade la
    /// comprobación a `/health/ready` y lo cierra al parar.
    pub fn pool(&self) -> Pool {
        self.database.usage.mark();
        self.database.pool.clone()
    }
}

impl<D, A, M> Resources<D, Cursors, A, M> {
    /// Firmante de cursores con la clave de `CURSOR_HMAC_KEY`.
    pub fn cursor_signer(&self) -> CursorSigner {
        self.cursors.usage.mark();
        self.cursors.signer.clone()
    }
}

impl<D, C, M> Resources<D, C, Auth, M> {
    /// Servicio de autenticación con el provider configurado y el resolver de la aplicación.
    ///
    /// Se pasa al estado de los routers que usan [`crate::auth::CurrentUser`] u
    /// [`crate::auth::OptionalUser`]. Puede fallar al arrancar: el verificador directo
    /// descarga aquí el JWKS.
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
    /// Servidor MCP con las tools de la aplicación, que se añade con
    /// [`Application::with_mcp`](crate::Application::with_mcp).
    ///
    /// Comparte con [`Resources::auth_service`] el emisor, las claves y el `resolver`: una
    /// identidad es el mismo usuario local en la API y en MCP. Falla al arrancar si una tool
    /// no cumple las reglas de [`crate::mcp::Tool`] o si `MCP_RESOURCE_URL` coincide con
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
    /// Construye lo declarado con la configuración de `sources` o, si no se indicó, del entorno.
    pub(crate) fn build(context: &Context, mut sources: Sources) -> Result<Self, ConfigError> {
        Ok(Self {
            database: D::build(context, &mut sources)?,
            cursors: C::build(context, &mut sources)?,
            auth: A::build(context, &mut sources)?,
            mcp: M::build(context, &mut sources)?,
        })
    }

    /// Copia que comparte el registro de uso, para revisarlo después de `build_app`.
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

    /// Nombres de los componentes declarados que `build_app` no pidió.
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

/// PostgreSQL; ver [`Components::database`] y [`Components::database_with`].
#[derive(Clone)]
pub struct Database {
    pool: Pool,
    usage: Usage,
}

/// Firma de cursores; ver [`Components::cursors`] y [`Components::cursors_with`].
#[derive(Clone)]
pub struct Cursors {
    signer: CursorSigner,
    usage: Usage,
}

/// Autenticación con `AUTH_PROVIDER`; ver [`Components::auth`].
#[derive(Clone)]
pub struct Auth {
    configuration: Arc<AuthConfiguration>,
    /// Verificador construido la primera vez que se pide: lo comparten la API y MCP, con una
    /// sola descarga y caché del JWKS.
    #[cfg(feature = "auth-jwt")]
    provider: Arc<tokio::sync::OnceCell<JwtProvider>>,
    usage: Usage,
}

impl Auth {
    #[cfg(feature = "auth-jwt")]
    pub(crate) async fn jwt_provider(&self) -> Result<JwtProvider, crate::Error> {
        let AuthConfiguration::Jwt(config) = &*self.configuration;
        self.provider
            .get_or_try_init(|| JwtProvider::new(config.clone()))
            .await
            .cloned()
    }

    /// Sin `auth-jwt` no hay ningún provider configurable: el `match` vacío lo demuestra.
    #[cfg(all(feature = "mcp", not(feature = "auth-jwt")))]
    pub(crate) fn configuration(&self) -> &AuthConfiguration {
        &self.configuration
    }
}

/// Servidor MCP con `MCP_RESOURCE_URL`; ver [`Components::mcp`].
#[cfg(feature = "mcp")]
#[derive(Clone)]
pub struct Mcp {
    config: Arc<crate::mcp::McpConfig>,
    usage: Usage,
}

/// Componente que puede declararse en [`Components`]: [`Database`], [`Cursors`], [`Auth`],
/// `Mcp` (feature `mcp`) o `()` (no declarado). Sellado: no puede implementarse fuera de
/// `wx_api`.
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

    /// Configuración indicada desde código; lo que falta se lee del entorno.
    #[derive(Default)]
    pub struct Sources {
        pub(crate) database: Option<DatabaseConfig>,
        pub(crate) cursors: Option<CursorSigner>,
        /// `AUTH_AUDIENCE` de los tokens de la API, que `Mcp` (declarado después de `Auth`)
        /// comprueba que sea distinta de su recurso antes de acceder a la red.
        #[cfg(all(feature = "mcp", feature = "auth-jwt"))]
        pub(crate) api_audience: Option<String>,
    }

    /// Datos del arranque que necesitan los componentes. El módulo es privado: fuera del crate
    /// no puede nombrarse.
    pub struct Context {
        /// Si el runtime elegido es Lambda.
        pub(crate) lambda: bool,
    }

    pub trait Build: Sized + Clone + Send + Sync + 'static {
        /// Valida la configuración de `sources` o del entorno sin acceder a la red.
        fn build(context: &Context, sources: &mut Sources) -> Result<Self, ConfigError>;
        /// Nombre en el log de arranque; `None` si no se declaró.
        fn name(&self) -> Option<&'static str>;
        /// Si `build_app` lo pidió.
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
            // Crea el pool sin conectar: `run` comprueba la conexión después de `build_app`.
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
                "MCP_RESOURCE_URL y AUTH_AUDIENCE deben ser distintos: los tokens de la API y \
                 los de MCP no son intercambiables",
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

/// Registro compartido de si `build_app` pidió el componente.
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
        // Ninguna de estas variables existe en las pruebas: si se leyeran, `build` fallaría.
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
            "el uso se comparte con la copia"
        );
    }
}
