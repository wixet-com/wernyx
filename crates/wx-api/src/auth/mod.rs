use std::{future::Future, pin::Pin, sync::Arc};

use axum::{extract::FromRequestParts, http::request::Parts};
use serde::Deserialize;
use uuid::Uuid;
use validator::Validate;

use super::http::ApiError;

pub mod providers;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthIdentity {
    pub issuer: String,
    pub subject: String,
    pub profile: Option<AuthProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
pub struct AuthProfile {
    #[serde(deserialize_with = "crate::input::trim")]
    #[validate(length(min = 1, max = 100), non_control_character)]
    pub name: String,
    #[serde(deserialize_with = "crate::input::trim")]
    #[validate(length(max = 320), email)]
    pub email: String,
}

/// Normalize and validate optional claims without requiring a profile for existing links.
#[cfg(any(feature = "auth-better-auth-jwt", feature = "auth-aws-gateway"))]
pub(crate) fn auth_profile(
    name: Option<String>,
    email: Option<String>,
) -> Result<Option<AuthProfile>, ()> {
    let (Some(name), Some(email)) = (name, email) else {
        return Ok(None);
    };
    // Ejecutar exactamente los normalizadores declarados en el DTO, también
    // para los claims de AWS que ya vienen como strings en el contexto.
    let profile = AuthProfile::deserialize(serde::de::value::MapDeserializer::<
        _,
        serde::de::value::Error,
    >::new(
        [("name", name), ("email", email)].into_iter()
    ))
    .map_err(|_| ())?;
    profile.validate().map_err(|_| ())?;
    Ok(Some(profile))
}

pub trait AuthenticatedUser: Clone + Send + Sync + 'static {
    fn id(&self) -> Uuid;
    fn email(&self) -> &str;
}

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
type ResolveFuture<'a, U> = Pin<Box<dyn Future<Output = anyhow::Result<Option<U>>> + Send + 'a>>;

trait ProviderAdapter: Send + Sync {
    fn authenticate<'a>(&'a self, parts: &'a Parts) -> AuthFuture<'a>;
}

impl<P: AuthenticationProvider> ProviderAdapter for P {
    fn authenticate<'a>(&'a self, parts: &'a Parts) -> AuthFuture<'a> {
        Box::pin(AuthenticationProvider::authenticate(self, parts))
    }
}

trait ResolverAdapter<U>: Send + Sync {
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

/// Authentication dependencies attached to a router as an Extension.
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

async fn resolve_request_user<U: AuthenticatedUser>(
    parts: &mut Parts,
) -> Result<ResolvedUser<U>, ApiError> {
    if let Some(cached) = parts.extensions.get::<ResolvedUser<U>>() {
        return Ok(cached.clone());
    }

    let service = parts
        .extensions
        .get::<AuthService<U>>()
        .cloned()
        .ok_or_else(|| {
            ApiError::Internal(anyhow::anyhow!(
                "AuthService is missing from request extensions"
            ))
        })?;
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

impl<S, U> FromRequestParts<S> for CurrentUser<U>
where
    S: Send + Sync,
    U: AuthenticatedUser,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        match resolve_request_user(parts).await? {
            ResolvedUser::User(user) => Ok(Self(user)),
            ResolvedUser::Anonymous => Err(ApiError::Unauthorized),
            ResolvedUser::Unlinked => Err(ApiError::Forbidden),
        }
    }
}

impl<S, U> FromRequestParts<S> for OptionalUser<U>
where
    S: Send + Sync,
    U: AuthenticatedUser,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        match resolve_request_user(parts).await? {
            ResolvedUser::User(user) => Ok(Self(Some(user))),
            ResolvedUser::Anonymous => Ok(Self(None)),
            ResolvedUser::Unlinked => Err(ApiError::Forbidden),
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
        extract::Extension,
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
            .layer(Extension(service));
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
            .layer(Extension(service));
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
            .layer(Extension(service));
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
            .layer(Extension(service));
        let response = app.oneshot(Request::new(Body::empty())).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(body_json(response).await["code"], "forbidden");
        let (service, _, _) = setup(ProviderResult::Identity, None, false);
        let response = Router::new()
            .route(
                "/",
                get(|OptionalUser::<TestUser>(_): OptionalUser<TestUser>| async { StatusCode::OK }),
            )
            .layer(Extension(service))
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
            .layer(Extension(service));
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
            .layer(Extension(service));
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
            .layer(Extension(service));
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
    async fn missing_service_is_internal_error() {
        let app = Router::new().route(
            "/",
            get(|OptionalUser::<TestUser>(_): OptionalUser<TestUser>| async { StatusCode::OK }),
        );
        assert_eq!(
            app.oneshot(Request::new(Body::empty()))
                .await
                .unwrap()
                .status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[tokio::test]
    async fn public_handler_does_not_authenticate() {
        let (service, provider_calls, resolver_calls) =
            setup(ProviderResult::Identity, Some(user()), false);
        let app = Router::new()
            .route("/", get(|| async { StatusCode::OK }))
            .layer(Extension(service));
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
            .layer(Extension(service));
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
}
