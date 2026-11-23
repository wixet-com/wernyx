//! Solo confía en el contexto original de HTTP API v2 preservado por lambda_http.
//! IAM debe impedir invocaciones directas de la función por actores no confiables.

use axum::http::{header::AUTHORIZATION, request::Parts};
use lambda_http::{RequestExt, request::RequestContext};

use super::super::{AuthIdentity, AuthProfile, AuthenticationProvider};
use crate::{
    error::{ConfigError, ensure_config},
    http::ApiError,
};

/// API y cuenta de AWS cuyo authorizer se acepta, e issuer de los tokens que verifica.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct AwsGatewayConfig {
    pub api_id: String,
    pub account_id: String,
    pub issuer: String,
}

impl AwsGatewayConfig {
    /// Sin validar: [`AwsGatewayProvider::new`] llama a [`Self::validate`].
    pub fn new(
        api_id: impl Into<String>,
        account_id: impl Into<String>,
        issuer: impl Into<String>,
    ) -> Self {
        Self {
            api_id: api_id.into(),
            account_id: account_id.into(),
            issuer: issuer.into(),
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        ensure_config!(
            !self.api_id.is_empty()
                && self.api_id.len() <= 128
                && self.api_id.bytes().all(|b| b.is_ascii_alphanumeric()),
            "AUTH_AWS_API_ID",
            "AUTH_AWS_API_ID no es válido"
        );
        ensure_config!(
            self.account_id.len() == 12 && self.account_id.bytes().all(|b| b.is_ascii_digit()),
            "AUTH_AWS_ACCOUNT_ID",
            "AUTH_AWS_ACCOUNT_ID debe tener 12 dígitos"
        );
        ensure_config!(
            !self.issuer.is_empty() && self.issuer.len() <= 2048,
            "AUTH_ISSUER",
            "AUTH_ISSUER no es válido"
        );
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct AwsGatewayProvider {
    config: AwsGatewayConfig,
}

impl AwsGatewayProvider {
    pub fn new(config: AwsGatewayConfig) -> Result<Self, ConfigError> {
        config.validate()?;
        Ok(Self { config })
    }
}

impl AuthenticationProvider for AwsGatewayProvider {
    async fn authenticate(&self, parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        let Some(RequestContext::ApiGatewayV2(context)) = parts.request_context_ref() else {
            return Err(ApiError::Unauthorized);
        };
        if context.apiid.as_deref() != Some(&self.config.api_id)
            || context.account_id.as_deref() != Some(&self.config.account_id)
        {
            return Err(ApiError::Unauthorized);
        }
        let jwt = context
            .authorizer
            .as_ref()
            .and_then(|authorizer| authorizer.jwt.as_ref());
        let Some(jwt) = jwt else {
            // Un Bearer enviado a una ruta pública sin authorizer no es identidad verificada.
            if parts.headers.contains_key(AUTHORIZATION) || context.authorizer.is_some() {
                return Err(ApiError::Unauthorized);
            }
            return Ok(None);
        };
        if jwt.claims.get("iss") != Some(&self.config.issuer) {
            return Err(ApiError::Unauthorized);
        }
        let subject = jwt.claims.get("sub").ok_or(ApiError::Unauthorized)?;
        let profile = AuthProfile::from_claims(
            jwt.claims.get("name").cloned(),
            jwt.claims.get("email").cloned(),
        )
        .map_err(|_| ApiError::Unauthorized)?;
        AuthIdentity::new(self.config.issuer.clone(), subject.clone(), profile)
            .map(Some)
            .map_err(|_| ApiError::Unauthorized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn provider() -> AwsGatewayProvider {
        AwsGatewayProvider::new(AwsGatewayConfig::new(
            "abc123",
            "123456789012",
            "https://auth.example.com",
        ))
        .unwrap()
    }

    fn event() -> Value {
        json!({
            "version": "2.0", "routeKey": "GET /me", "rawPath": "/me", "rawQueryString": "",
            "requestContext": {"accountId": "123456789012", "apiId": "abc123", "stage": "$default", "requestId": "test", "timeEpoch": 0,
                "http": {"method": "GET", "path": "/me", "protocol": "HTTP/1.1", "sourceIp": "127.0.0.1", "userAgent": "test"},
                "authorizer": {"jwt": {"claims": {"iss": "https://auth.example.com", "sub": "external-user", "name": "  Ana García  ", "email": "  ana@example.com  "}, "scopes": []}}
            }, "isBase64Encoded": false
        })
    }

    fn parts(event: &Value) -> Parts {
        lambda_http::request::from_reader(serde_json::to_vec(event).unwrap().as_slice())
            .unwrap()
            .into_parts()
            .0
    }

    #[tokio::test]
    async fn reads_verified_claims_from_real_lambda_http_event_conversion() {
        let identity = provider()
            .authenticate(&parts(&event()))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(identity.subject, "external-user");
        assert_eq!(identity.issuer, "https://auth.example.com");
        assert_eq!(identity.profile.as_ref().unwrap().name, "Ana García");
        assert_eq!(identity.profile.as_ref().unwrap().email, "ana@example.com");
    }

    #[tokio::test]
    async fn axum_preserves_lambda_context_until_current_user_extraction() {
        use crate::auth::{AuthService, AuthenticatedUser, CurrentUser, UserResolver};
        use axum::{Router, body::to_bytes, routing::get};
        use tower::ServiceExt;

        #[derive(Clone)]
        struct LocalUser;
        impl AuthenticatedUser for LocalUser {
            fn id(&self) -> uuid::Uuid {
                uuid::Uuid::nil()
            }
            fn email(&self) -> &str {
                "local@example.com"
            }
        }
        struct Resolver;
        impl UserResolver for Resolver {
            type User = LocalUser;
            async fn resolve(&self, identity: &AuthIdentity) -> anyhow::Result<Option<LocalUser>> {
                assert_eq!(identity.subject, "external-user");
                Ok(Some(LocalUser))
            }
        }
        let app =
            Router::new()
                .route(
                    "/me",
                    get(|CurrentUser(user): CurrentUser<LocalUser>| async move {
                        user.email().to_owned()
                    }),
                )
                .with_state(AuthService::new(provider(), Resolver));
        let request =
            lambda_http::request::from_reader(serde_json::to_vec(&event()).unwrap().as_slice())
                .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        assert_eq!(
            to_bytes(response.into_body(), 4096).await.unwrap(),
            "local@example.com"
        );
    }

    #[tokio::test]
    async fn rejects_missing_context_wrong_gateway_and_invalid_claims() {
        let plain = axum::http::Request::builder()
            .header("x-user-id", "external-user")
            .body(())
            .unwrap()
            .into_parts()
            .0;
        assert!(matches!(
            provider().authenticate(&plain).await,
            Err(ApiError::Unauthorized)
        ));
        for path in ["apiId", "accountId"] {
            let mut event = event();
            event["requestContext"][path] = json!("wrong");
            assert!(matches!(
                provider().authenticate(&parts(&event)).await,
                Err(ApiError::Unauthorized)
            ));
        }
        for (field, value) in [("sub", ""), ("iss", "https://other.example.com")] {
            let mut event = event();
            event["requestContext"]["authorizer"]["jwt"]["claims"][field] = json!(value);
            assert!(matches!(
                provider().authenticate(&parts(&event)).await,
                Err(ApiError::Unauthorized)
            ));
        }
        let mut event = event();
        event["requestContext"]["authorizer"]["jwt"]["claims"]
            .as_object_mut()
            .unwrap()
            .remove("sub");
        assert!(matches!(
            provider().authenticate(&parts(&event)).await,
            Err(ApiError::Unauthorized)
        ));
    }

    #[tokio::test]
    async fn profile_is_optional_but_complete_invalid_or_control_name_is_rejected() {
        let mut incomplete = event();
        incomplete["requestContext"]["authorizer"]["jwt"]["claims"]
            .as_object_mut()
            .unwrap()
            .remove("email");
        let identity = provider()
            .authenticate(&parts(&incomplete))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(identity.profile, None);

        let mut missing = event();
        missing["requestContext"]["authorizer"]["jwt"]["claims"]
            .as_object_mut()
            .unwrap()
            .remove("name");
        assert_eq!(
            provider()
                .authenticate(&parts(&missing))
                .await
                .unwrap()
                .unwrap()
                .profile,
            None
        );

        for (name, email) in [
            (" ".to_owned(), "valid@example.com".to_owned()),
            ("Valid Name".to_owned(), " ".to_owned()),
            ("A".repeat(101), "valid@example.com".to_owned()),
            ("Bad\u{0000}Name".to_owned(), "valid@example.com".to_owned()),
            ("Valid Name".to_owned(), "not-an-email".to_owned()),
        ] {
            let mut invalid = event();
            invalid["requestContext"]["authorizer"]["jwt"]["claims"]["name"] = json!(name);
            invalid["requestContext"]["authorizer"]["jwt"]["claims"]["email"] = json!(email);
            assert!(matches!(
                provider().authenticate(&parts(&invalid)).await,
                Err(ApiError::Unauthorized)
            ));
        }
    }

    #[tokio::test]
    async fn public_route_can_be_anonymous_but_does_not_trust_headers_or_downgrade_credentials() {
        let mut event = event();
        event["requestContext"]
            .as_object_mut()
            .unwrap()
            .remove("authorizer");
        event["headers"] = json!({"x-user-id": "forged", "x-user-email": "forged@example.com"});
        assert!(
            provider()
                .authenticate(&parts(&event))
                .await
                .unwrap()
                .is_none()
        );
        event["headers"]["authorization"] = json!("Bearer unverified");
        assert!(matches!(
            provider().authenticate(&parts(&event)).await,
            Err(ApiError::Unauthorized)
        ));
    }
}
