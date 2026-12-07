use std::{future::Future, pin::Pin, sync::Arc};

use axum::{
    extract::{FromRef, FromRequestParts},
    http::{header::AUTHORIZATION, request::Parts},
};
use serde::Deserialize;
use uuid::Uuid;
use validator::Validate;

use super::http::ApiError;

pub mod providers;
#[cfg(any(test, feature = "test-util"))]
pub mod testing;

/// Maximum length of a Bearer token accepted by [`bearer_token`].
pub const MAX_BEARER_TOKEN_BYTES: usize = 16 * 1024;
const MAX_ISSUER_BYTES: usize = 2048;
const MAX_SUBJECT_BYTES: usize = 512;

/// Verified external identity from an [`AuthenticationProvider`].
///
/// Only built with [`AuthIdentity::new`], which validates issuer and subject; this way all
/// providers, including the application's, apply the same rules.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuthIdentity {
    pub issuer: String,
    pub subject: String,
    /// Optional profile to provision a new account; it is not part of the link.
    pub profile: Option<AuthProfile>,
}

impl AuthIdentity {
    /// Validates issuer (non-empty, up to 2048 bytes) and subject (non-empty, up to 512 bytes),
    /// both without control characters. It does not normalize: the link uses the exact values.
    pub fn new(
        issuer: impl Into<String>,
        subject: impl Into<String>,
        profile: Option<AuthProfile>,
    ) -> Result<Self, InvalidIdentity> {
        let (issuer, subject) = (issuer.into(), subject.into());
        let valid = |value: &str, max: usize| {
            !value.is_empty() && value.len() <= max && !value.chars().any(char::is_control)
        };
        if !valid(&issuer, MAX_ISSUER_BYTES) || !valid(&subject, MAX_SUBJECT_BYTES) {
            return Err(InvalidIdentity(()));
        }
        Ok(Self {
            issuer,
            subject,
            profile,
        })
    }
}

/// Normalized name and email supplied by the issuer to provision an account.
///
/// Only built with [`AuthProfile::new`] or [`AuthProfile::from_claims`], which trim outer
/// whitespace and validate length, characters and email format.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AuthProfile {
    pub name: String,
    pub email: String,
}

impl AuthProfile {
    /// Normalizes and validates a complete profile.
    pub fn new(name: impl Into<String>, email: impl Into<String>) -> Result<Self, InvalidIdentity> {
        Self::from_claims(Some(name.into()), Some(email.into()))?.ok_or(InvalidIdentity(()))
    }

    /// Profile from optional claims: `None` if any is missing (an already linked identity does
    /// not need them) and an error if they are present but invalid.
    pub fn from_claims(
        name: Option<String>,
        email: Option<String>,
    ) -> Result<Option<Self>, InvalidIdentity> {
        let (Some(name), Some(email)) = (name, email) else {
            return Ok(None);
        };
        // Run exactly the normalizers and validators declared in the DTO.
        let claims = ProfileClaims::deserialize(serde::de::value::MapDeserializer::<
            _,
            serde::de::value::Error,
        >::new(
            [("name", name), ("email", email)].into_iter()
        ))
        .map_err(|_| InvalidIdentity(()))?;
        claims.validate().map_err(|_| InvalidIdentity(()))?;
        Ok(Some(Self {
            name: claims.name,
            email: claims.email,
        }))
    }
}

#[derive(Deserialize, Validate)]
struct ProfileClaims {
    #[serde(deserialize_with = "crate::input::trim")]
    #[validate(length(min = 1, max = 100), non_control_character)]
    name: String,
    #[serde(deserialize_with = "crate::input::trim")]
    #[validate(length(max = 320), email)]
    email: String,
}

/// Identity or profile rejected by [`AuthIdentity::new`] or [`AuthProfile::from_claims`].
///
/// It does not include the received value. A provider translates it to [`ApiError::Unauthorized`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidIdentity(());

impl std::fmt::Display for InvalidIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid external identity")
    }
}

impl std::error::Error for InvalidIdentity {}

/// `Authorization: Bearer <token>` token, with the strict parsing of the bundled providers.
///
/// - No header: `Ok(None)` (anonymous request).
/// - Several headers, another scheme, an empty token, one with whitespace or one longer than
///   [`MAX_BEARER_TOKEN_BYTES`]: [`ApiError::Unauthorized`]. The scheme is case-insensitive.
///
/// It does not verify the token: that is the provider's job.
pub fn bearer_token(parts: &Parts) -> Result<Option<&str>, ApiError> {
    let mut headers = parts.headers.get_all(AUTHORIZATION).iter();
    let Some(value) = headers.next() else {
        return Ok(None);
    };
    if headers.next().is_some() {
        return Err(ApiError::Unauthorized);
    }
    let value = value.to_str().map_err(|_| ApiError::Unauthorized)?;
    let Some((scheme, token)) = value.split_once(' ') else {
        return Err(ApiError::Unauthorized);
    };
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.len() > MAX_BEARER_TOKEN_BYTES
        || token.bytes().any(|b| b.is_ascii_whitespace())
    {
        return Err(ApiError::Unauthorized);
    }
    Ok(Some(token))
}

pub trait AuthenticatedUser: Clone + Send + Sync + 'static {
    fn id(&self) -> Uuid;
    fn email(&self) -> &str;
}

/// Gets the verified identity of a request.
///
/// `Ok(None)` only if there is no credential; an invalid credential is
/// [`ApiError::Unauthorized`] and a dependency failure is
/// [`ApiError::AuthenticationUnavailable`]. The bundled ones are in [`providers`]; for your
/// own, see «Custom provider» in [`guides::authentication`](crate::guides::authentication).
pub trait AuthenticationProvider: Send + Sync + 'static {
    fn authenticate(
        &self,
        parts: &Parts,
    ) -> impl Future<Output = Result<Option<AuthIdentity>, ApiError>> + Send;
}

pub trait UserResolver: Send + Sync + 'static {
    type User: AuthenticatedUser;

    fn resolve(
        &self,
        identity: &AuthIdentity,
    ) -> impl Future<Output = anyhow::Result<Option<Self::User>>> + Send;
}

type AuthFuture<'a> =
    Pin<Box<dyn Future<Output = Result<Option<AuthIdentity>, ApiError>> + Send + 'a>>;
pub(crate) type ResolveFuture<'a, U> =
    Pin<Box<dyn Future<Output = anyhow::Result<Option<U>>> + Send + 'a>>;

trait ProviderAdapter: Send + Sync {
    fn authenticate<'a>(&'a self, parts: &'a Parts) -> AuthFuture<'a>;
}

impl<P: AuthenticationProvider> ProviderAdapter for P {
    fn authenticate<'a>(&'a self, parts: &'a Parts) -> AuthFuture<'a> {
        Box::pin(AuthenticationProvider::authenticate(self, parts))
    }
}

pub(crate) trait ResolverAdapter<U>: Send + Sync {
    fn resolve<'a>(&'a self, identity: &'a AuthIdentity) -> ResolveFuture<'a, U>;
}

impl<R, U> ResolverAdapter<U> for R
where
    R: UserResolver<User = U>,
    U: AuthenticatedUser,
{
    fn resolve<'a>(&'a self, identity: &'a AuthIdentity) -> ResolveFuture<'a, U> {
        Box::pin(UserResolver::resolve(self, identity))
    }
}

/// Application provider and resolver, built once at startup with
/// [`Resources::auth_service`](crate::Resources::auth_service).
///
/// It goes in the state of the routers that use [`CurrentUser`] or [`OptionalUser`]: the state must
/// implement `FromRef` to `AuthService<U>`. If it is missing, the handler does not compile.
/// Cloning it only copies two pointers.
pub struct AuthService<U: AuthenticatedUser> {
    provider: Arc<dyn ProviderAdapter>,
    resolver: Arc<dyn ResolverAdapter<U>>,
}

impl<U: AuthenticatedUser> Clone for AuthService<U> {
    fn clone(&self) -> Self {
        Self {
            provider: Arc::clone(&self.provider),
            resolver: Arc::clone(&self.resolver),
        }
    }
}

impl<U: AuthenticatedUser> AuthService<U> {
    pub fn new<P, R>(provider: P, resolver: R) -> Self
    where
        P: AuthenticationProvider,
        R: UserResolver<User = U>,
    {
        Self {
            provider: Arc::new(provider),
            resolver: Arc::new(resolver),
        }
    }
}

pub struct CurrentUser<U: AuthenticatedUser>(pub Arc<U>);
pub struct OptionalUser<U: AuthenticatedUser>(pub Option<Arc<U>>);

// Extension presence distinguishes cached anonymous/unlinked identities from uncached requests.
#[derive(Clone)]
enum ResolvedUser<U> {
    Anonymous,
    Unlinked,
    User(Arc<U>),
}

async fn resolve_request_user<S, U>(
    parts: &mut Parts,
    state: &S,
) -> Result<ResolvedUser<U>, ApiError>
where
    U: AuthenticatedUser,
    AuthService<U>: FromRef<S>,
{
    if let Some(cached) = parts.extensions.get::<ResolvedUser<U>>() {
        return Ok(cached.clone());
    }

    let service = AuthService::<U>::from_ref(state);
    let Some(identity) = service.provider.authenticate(parts).await? else {
        let result = ResolvedUser::Anonymous;
        parts.extensions.insert(result.clone());
        return Ok(result);
    };
    let resolved = service
        .resolver
        .resolve(&identity)
        .await
        .map_err(ApiError::Internal)?
        .map(Arc::new)
        .map(ResolvedUser::User)
        .unwrap_or(ResolvedUser::Unlinked);
    if let ResolvedUser::User(user) = &resolved {
        crate::observability::record_user_id(user.id());
    }
    parts.extensions.insert(resolved.clone());
    Ok(resolved)
}

/// Requires a hydrated local user: `401` without identity, `403` without a local link.
///
/// The router state must provide the [`AuthService<U>`] (`AuthService<U>: FromRef<S>`); if
/// not, the handler does not compile (see [`guides::components`](crate::guides::components)):
///
/// ```compile_fail,E0308
/// use axum::{Router, routing::get};
/// use wx_api::auth::{AuthenticatedUser, CurrentUser};
/// # #[derive(Clone)] struct User;
/// # impl AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
/// #     fn email(&self) -> &str { "" }
/// # }
/// async fn me(CurrentUser(_user): CurrentUser<User>) {}
///
/// // Without AuthService<User> in the state: does not compile.
/// let router: Router = Router::new().route("/me", get(me));
/// ```
///
/// With the service in the state, it compiles:
///
/// ```
/// use axum::{Router, routing::get};
/// use wx_api::auth::{AuthService, AuthenticatedUser, CurrentUser};
/// # #[derive(Clone)] struct User;
/// # impl AuthenticatedUser for User {
/// #     fn id(&self) -> uuid::Uuid { uuid::Uuid::nil() }
/// #     fn email(&self) -> &str { "" }
/// # }
/// async fn me(CurrentUser(_user): CurrentUser<User>) {}
///
/// fn router(auth: AuthService<User>) -> Router {
///     Router::new().route("/me", get(me)).with_state(auth)
/// }
/// ```
impl<S, U> FromRequestParts<S> for CurrentUser<U>
where
    S: Send + Sync,
    U: AuthenticatedUser,
    AuthService<U>: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match resolve_request_user(parts, state).await? {
            ResolvedUser::User(user) => Ok(Self(user)),
            ResolvedUser::Anonymous => Err(ApiError::Unauthorized),
            ResolvedUser::Unlinked => Err(ApiError::AccountNotLinked),
        }
    }
}

/// Local user if there is an identity: `None` only without a credential. Like [`CurrentUser`],
/// it requires `AuthService<U>: FromRef<S>` at compile time.
impl<S, U> FromRequestParts<S> for OptionalUser<U>
where
    S: Send + Sync,
    U: AuthenticatedUser,
    AuthService<U>: FromRef<S>,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match resolve_request_user(parts, state).await? {
            ResolvedUser::User(user) => Ok(Self(Some(user))),
            ResolvedUser::Anonymous => Ok(Self(None)),
            ResolvedUser::Unlinked => Err(ApiError::AccountNotLinked),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use axum::{
        Router,
        body::Body,
        http::{Request, StatusCode},
        routing::get,
    };
    use serde_json::Value;
    use tower::ServiceExt;

    use super::*;

    #[derive(Clone, Debug)]
    struct TestUser {
        id: Uuid,
        email: String,
        display_name: String,
    }
    impl AuthenticatedUser for TestUser {
        fn id(&self) -> Uuid {
            self.id
        }
        fn email(&self) -> &str {
            &self.email
        }
    }

    #[derive(Clone, Copy)]
    enum ProviderResult {
        Anonymous,
        Identity,
        Invalid,
        Unavailable,
    }
    struct FakeProvider {
        result: ProviderResult,
        calls: Arc<AtomicUsize>,
    }
    impl AuthenticationProvider for FakeProvider {
        async fn authenticate(&self, _parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            match self.result {
                ProviderResult::Anonymous => Ok(None),
                ProviderResult::Identity => Ok(Some(AuthIdentity {
                    issuer: "test".into(),
                    subject: "subject".into(),
                    profile: None,
                })),
                ProviderResult::Invalid => Err(ApiError::Unauthorized),
                ProviderResult::Unavailable => Err(ApiError::AuthenticationUnavailable),
            }
        }
    }

    struct FakeResolver {
        user: Option<TestUser>,
        fail: bool,
        calls: Arc<AtomicUsize>,
    }
    impl UserResolver for FakeResolver {
        type User = TestUser;
        async fn resolve(&self, _identity: &AuthIdentity) -> anyhow::Result<Option<TestUser>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                anyhow::bail!("resolver failure")
            }
            Ok(self.user.clone())
        }
    }

    fn setup(
        result: ProviderResult,
        user: Option<TestUser>,
        fail: bool,
    ) -> (AuthService<TestUser>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let provider_calls = Arc::new(AtomicUsize::new(0));
        let resolver_calls = Arc::new(AtomicUsize::new(0));
        let service = AuthService::new(
            FakeProvider {
                result,
                calls: provider_calls.clone(),
            },
            FakeResolver {
                user,
                fail,
                calls: resolver_calls.clone(),
            },
        );
        (service, provider_calls, resolver_calls)
    }

    fn user() -> TestUser {
        TestUser {
            id: Uuid::nil(),
            email: "user@example.test".into(),
            display_name: "Full Name".into(),
        }
    }
    async fn body_json(response: axum::response::Response) -> Value {
        serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn required_user_rejects_anonymous_with_bearer_challenge() {
        let (service, _, _) = setup(ProviderResult::Anonymous, None, false);
        let app = Router::new()
            .route(
                "/",
                get(|CurrentUser::<TestUser>(_): CurrentUser<TestUser>| async { StatusCode::OK }),
            )
            .with_state(service);
        let response = app.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers()[axum::http::header::WWW_AUTHENTICATE],
            "Bearer"
        );
        assert_eq!(body_json(response).await["code"], "unauthorized");
    }

    #[tokio::test]
    async fn optional_user_accepts_anonymous() {
        let (service, _, _) = setup(ProviderResult::Anonymous, None, false);
        let app = Router::new()
            .route(
                "/",
                get(
                    |OptionalUser::<TestUser>(user): OptionalUser<TestUser>| async move {
                        if user.is_none() {
                            StatusCode::OK
                        } else {
                            StatusCode::BAD_REQUEST
                        }
                    },
                ),
            )
            .with_state(service);
        assert_eq!(
            app.oneshot(Request::new(Body::empty()))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn resolves_complete_user_and_caches_across_extractors() {
        let (service, provider_calls, resolver_calls) =
            setup(ProviderResult::Identity, Some(user()), false);
        let app = Router::new()
            .route(
                "/",
                get(
                    |CurrentUser::<TestUser>(a): CurrentUser<TestUser>,
                     OptionalUser::<TestUser>(b): OptionalUser<TestUser>| async move {
                        let b = b.unwrap();
                        assert_eq!(a.display_name, "Full Name");
                        assert!(Arc::ptr_eq(&a, &b));
                        assert_eq!(a.email(), "user@example.test");
                        assert_eq!(a.id(), Uuid::nil());
                        StatusCode::OK
                    },
                ),
            )
            .with_state(service);
        assert_eq!(
            app.oneshot(Request::new(Body::empty()))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(provider_calls.load(Ordering::SeqCst), 1);
        assert_eq!(resolver_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn authenticated_but_unlinked_user_is_forbidden() {
        let (service, _, _) = setup(ProviderResult::Identity, None, false);
        let app = Router::new()
            .route(
                "/",
                get(|CurrentUser::<TestUser>(_): CurrentUser<TestUser>| async { StatusCode::OK }),
            )
            .with_state(service);
        let response = app.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(body_json(response).await["code"], "account_not_linked");
        let (service, _, _) = setup(ProviderResult::Identity, None, false);
        let response = Router::new()
            .route(
                "/",
                get(|OptionalUser::<TestUser>(_): OptionalUser<TestUser>| async { StatusCode::OK }),
            )
            .with_state(service)
            .oneshot(Request::new(Body::empty()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn provider_errors_propagate_for_both_extractors() {
        for current in [true, false] {
            let (service, _, _) = setup(ProviderResult::Invalid, None, false);
            let app = Router::new();
            let app = if current {
                app.route(
                    "/",
                    get(|CurrentUser::<TestUser>(_): CurrentUser<TestUser>| async {
                        StatusCode::OK
                    }),
                )
            } else {
                app.route(
                    "/",
                    get(
                        |OptionalUser::<TestUser>(_): OptionalUser<TestUser>| async {
                            StatusCode::OK
                        },
                    ),
                )
            }
            .with_state(service);
            assert_eq!(
                app.oneshot(Request::new(Body::empty()))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let (service, _, _) = setup(ProviderResult::Unavailable, None, false);
        let app = Router::new()
            .route(
                "/",
                get(|OptionalUser::<TestUser>(_): OptionalUser<TestUser>| async { StatusCode::OK }),
            )
            .with_state(service);
        assert_eq!(
            app.oneshot(Request::new(Body::empty()))
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn resolver_failure_is_internal_error() {
        let (service, _, resolver_calls) = setup(ProviderResult::Identity, None, true);
        let app = Router::new()
            .route(
                "/",
                get(|OptionalUser::<TestUser>(_): OptionalUser<TestUser>| async { StatusCode::OK }),
            )
            .with_state(service);
        assert_eq!(
            app.oneshot(Request::new(Body::empty()))
                .await
                .unwrap()
                .status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(resolver_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn public_handler_does_not_authenticate() {
        let (service, provider_calls, resolver_calls) =
            setup(ProviderResult::Identity, Some(user()), false);
        let app = Router::new()
            .route("/", get(|| async { StatusCode::OK }))
            .with_state(service);
        assert_eq!(
            app.oneshot(Request::new(Body::empty()))
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(provider_calls.load(Ordering::SeqCst), 0);
        assert_eq!(resolver_calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn hydration_is_not_cached_between_requests() {
        let (service, provider_calls, resolver_calls) =
            setup(ProviderResult::Identity, Some(user()), false);
        let app = Router::new()
            .route(
                "/",
                get(|CurrentUser::<TestUser>(_): CurrentUser<TestUser>| async { StatusCode::OK }),
            )
            .with_state(service);
        for _ in 0..2 {
            assert_eq!(
                app.clone()
                    .oneshot(Request::new(Body::empty()))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
        }
        assert_eq!(provider_calls.load(Ordering::SeqCst), 2);
        assert_eq!(resolver_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn identity_rules_are_shared_by_every_provider() {
        let identity = AuthIdentity::new("https://issuer", "' OR TRUE --", None).unwrap();
        assert_eq!(
            identity.subject, "' OR TRUE --",
            "the subject is kept exactly"
        );
        for (issuer, subject) in [
            ("", "sub"),
            ("https://issuer", ""),
            ("https://issuer", "a\u{0000}b"),
            ("https://iss\nuer", "sub"),
            ("https://issuer", &"s".repeat(513)),
            (&"i".repeat(2049), "sub"),
        ] {
            let error = AuthIdentity::new(issuer, subject, None).unwrap_err();
            assert_eq!(error.to_string(), "invalid external identity");
        }
        assert!(AuthIdentity::new("https://issuer", "s".repeat(512), None).is_ok());
    }

    #[test]
    fn profiles_are_normalized_and_validated() {
        let profile = AuthProfile::new("  Ana García ", " ana@example.com ").unwrap();
        assert_eq!(
            (profile.name.as_str(), profile.email.as_str()),
            ("Ana García", "ana@example.com")
        );
        assert_eq!(AuthProfile::from_claims(Some("Ana".into()), None), Ok(None));
        assert_eq!(
            AuthProfile::from_claims(None, Some("a@example.com".into())),
            Ok(None)
        );
        for (name, email) in [
            (" ", "ana@example.com"),
            ("Ana", "no-email"),
            ("Ana\u{0007}", "ana@example.com"),
        ] {
            assert!(AuthProfile::new(name, email).is_err());
            assert!(AuthProfile::from_claims(Some(name.into()), Some(email.into())).is_err());
        }
    }

    #[test]
    fn bearer_token_parsing_is_strict() {
        use axum::http::HeaderValue;
        let parts = |values: &[&str]| {
            let mut parts = Request::new(()).into_parts().0;
            for value in values {
                parts
                    .headers
                    .append(AUTHORIZATION, HeaderValue::from_str(value).unwrap());
            }
            parts
        };
        assert_eq!(bearer_token(&parts(&[])).unwrap(), None);
        assert_eq!(
            bearer_token(&parts(&["Bearer abc.def"])).unwrap(),
            Some("abc.def")
        );
        assert_eq!(bearer_token(&parts(&["bEaReR abc"])).unwrap(), Some("abc"));
        let long = format!("Bearer {}", "a".repeat(MAX_BEARER_TOKEN_BYTES + 1));
        for invalid in [
            vec!["Basic abc"],
            vec!["Bearer "],
            vec!["Bearer"],
            vec!["Bearer a b"],
            vec!["Bearer a\tb"],
            vec!["Bearer a", "Bearer b"],
            vec![long.as_str()],
        ] {
            assert!(
                matches!(bearer_token(&parts(&invalid)), Err(ApiError::Unauthorized)),
                "{invalid:?}"
            );
        }
    }
}
