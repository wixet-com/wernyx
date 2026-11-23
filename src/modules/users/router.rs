use utoipa::OpenApi;
use wx_api::axum::{Router, extract::FromRef, routing::get};

use super::{
    application::UseCases,
    domain::{model::AppUser, repository::UserRepository},
    features,
};
use wx_api::auth::AuthService;
use wx_api::http::BearerAuth;
use wx_api::pagination::CursorSigner;

#[derive(OpenApi)]
#[openapi(paths(
    features::get_user::handler,
    features::list_users::handler,
    features::create_user::handler,
    features::delete_user::handler,
    features::me::handler,
    features::delete_me::handler,
), modifiers(&BearerAuth))]
struct UsersApi;

/// Estado de las rutas: casos de uso y autenticación (para `CurrentUser<AppUser>`).
#[derive(Clone)]
pub struct UsersState<R> {
    use_cases: UseCases<R>,
    auth: AuthService<AppUser>,
}

impl<R: Clone> FromRef<UsersState<R>> for UseCases<R> {
    fn from_ref(state: &UsersState<R>) -> Self {
        state.use_cases.clone()
    }
}

impl<R> FromRef<UsersState<R>> for AuthService<AppUser> {
    fn from_ref(state: &UsersState<R>) -> Self {
        state.auth.clone()
    }
}

pub fn router<R: UserRepository>(
    repository: R,
    signer: CursorSigner,
    auth: AuthService<AppUser>,
) -> (Router, utoipa::openapi::OpenApi) {
    let router = Router::new()
        .route(
            "/users/{id}",
            get(features::get_user::handler::<R>).delete(features::delete_user::handler::<R>),
        )
        .route(
            "/users",
            get(features::list_users::handler::<R>).post(features::create_user::handler::<R>),
        )
        .route(
            "/me",
            get(features::me::handler::<R>).delete(features::delete_me::handler::<R>),
        )
        .with_state(UsersState {
            use_cases: UseCases::new(repository, signer),
            auth,
        });

    (router, UsersApi::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openapi_preserves_endpoints_and_response_schemas() {
        let document = serde_json::to_value(UsersApi::openapi()).unwrap();
        assert_eq!(
            document["paths"]["/me"]["get"]["security"][0]["bearerAuth"],
            serde_json::json!([])
        );
        assert_eq!(
            document["components"]["securitySchemes"]["bearerAuth"]["scheme"],
            "bearer"
        );
        for status in ["401", "403", "500", "503"] {
            assert!(document["paths"]["/me"]["get"]["responses"][status].is_object());
        }
        let delete_me = &document["paths"]["/me"]["delete"];
        assert_eq!(
            delete_me["security"][0]["bearerAuth"],
            serde_json::json!([])
        );
        for status in ["204", "401", "403", "404", "500", "503"] {
            assert!(
                delete_me["responses"][status].is_object(),
                "DELETE /me {status}"
            );
        }

        for path in ["/users/{id}", "/users"] {
            let operation = &document["paths"][path]["get"];
            assert!(operation.is_object(), "Falta GET {path}");
            assert!(operation["responses"]["200"].is_object());
            assert!(operation["responses"]["500"].is_object());
        }

        let create = &document["paths"]["/users"]["post"];
        let delete = &document["paths"]["/users/{id}"]["delete"];
        for status in ["204", "404", "500"] {
            assert!(delete["responses"][status].is_object());
        }
        for method in ["get", "delete"] {
            let operation = &document["paths"]["/users/{id}"][method];
            assert!(operation["responses"]["400"].is_object());
            let id_schema = &operation["parameters"][0]["schema"];
            assert_eq!(id_schema["type"], "string");
            assert_eq!(id_schema["format"], "uuid");
        }
        assert!(document["paths"]["/users/{id}"]["get"]["responses"]["404"].is_object());
        assert!(create["responses"]["201"].is_object());
        assert!(create["responses"]["422"].is_object());
        let list = &document["paths"]["/users"]["get"];
        for status in ["400", "422"] {
            assert!(list["responses"][status].is_object());
        }
        let parameters = list["parameters"].as_array().unwrap();
        for name in [
            "limit",
            "after",
            "sort",
            "direction",
            "first_name",
            "last_name",
        ] {
            assert!(parameters.iter().any(|parameter| parameter["name"] == name));
        }
        let response_ref =
            list["responses"]["200"]["content"]["application/json"]["schema"]["$ref"]
                .as_str()
                .unwrap();
        let page_schema =
            &document["components"]["schemas"][response_ref.rsplit('/').next().unwrap()];
        for field in ["items", "next_cursor", "has_more"] {
            assert!(page_schema["properties"][field].is_object());
        }
        assert_eq!(
            create["requestBody"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/UserCreateRequest"
        );

        for schema in [
            "User",
            "UserRecord",
            "UserCreateRequest",
            "ApiErrorResponse",
            "ValidationIssue",
        ] {
            assert!(document["components"]["schemas"][schema].is_object());
        }
        assert_eq!(
            document["components"]["schemas"]["User"]["properties"]["id"]["format"],
            "uuid"
        );
        for field in ["first_name", "last_name"] {
            let schema =
                &document["components"]["schemas"]["UserCreateRequest"]["properties"][field];
            assert_eq!(schema["minLength"], 1);
            assert_eq!(schema["maxLength"], 100);
        }
    }
}
