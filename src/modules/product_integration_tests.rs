//! Prueba de aislamiento real mediante HTTP, CurrentUser, repositorios y PostgreSQL.
//! TEST_DATABASE_URL=postgres://... cargo test postgres_products -- --ignored

use anyhow::{Context, ensure};
use axum::{
    Extension, Router,
    body::{Body, to_bytes},
    http::{Method, Request, StatusCode},
};
use deadpool_postgres::{Manager, Pool};
use serde_json::{Value, json};
use tokio_postgres::NoTls;
use tower::ServiceExt;
use uuid::Uuid;

use super::{products, users};
use wx_api::{
    auth::{AuthIdentity, AuthService, AuthenticationProvider},
    http::ApiError,
    pagination::CursorSigner,
};

const ALICE: Uuid = Uuid::from_u128(1);
const BOB: Uuid = Uuid::from_u128(2);

struct Identity(Option<AuthIdentity>);
impl AuthenticationProvider for Identity {
    async fn authenticate(
        &self,
        _: &axum::http::request::Parts,
    ) -> Result<Option<AuthIdentity>, ApiError> {
        Ok(self.0.clone())
    }
}

fn app(pool: &Pool, subject: Option<&str>) -> Router {
    let metrics = users::infrastructure::UserMetrics::new(&wx_api::metrics::meter("users"));
    let user_repository = users::infrastructure::PostgresUserRepository::new(pool.clone(), metrics);
    let signer = CursorSigner::from_key([21; 32]);
    let (user_router, mut openapi) = users::router::router(user_repository.clone(), signer.clone());
    let (product_router, product_api) = products::router::router(
        products::infrastructure::PostgresProductRepository::new(pool.clone()),
        signer,
    );
    openapi.merge(product_api);
    // El documento combinado conserva los módulos y la seguridad del nuevo listado.
    assert!(openapi.paths.paths.contains_key("/users"));
    assert!(openapi.paths.paths.contains_key("/products"));
    user_router
        .merge(product_router)
        .layer(Extension(AuthService::new(
            Identity(subject.map(|subject| AuthIdentity {
                issuer: "https://auth.example.test".into(),
                subject: subject.into(),
                profile: None,
            })),
            user_repository,
        )))
}

async fn send(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> anyhow::Result<(StatusCode, Value)> {
    let mut request = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(value) => {
            request = request.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app.clone().oneshot(request.body(body)?).await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)?
    };
    Ok((status, body))
}

async fn create(app: &Router, owner: Uuid, name: &str, description: &str) -> anyhow::Result<Uuid> {
    let (status, body) = send(
        app,
        Method::POST,
        "/products",
        Some(json!({"name": name, "description": description})),
    )
    .await?;
    ensure!(
        status == StatusCode::CREATED,
        "No se crea el producto: {status} {body}"
    );
    let id = Uuid::parse_str(body["id"].as_str().context("Falta ID")?)?;
    ensure!(id.get_version_num() == 7, "ID no generado como UUIDv7");
    ensure!(
        body["user_id"] == owner.to_string(),
        "Propietario incorrecto"
    );
    ensure!(
        body["name"] == name.trim() && body["description"] == description.trim(),
        "No se normalizan los datos"
    );
    Ok(id)
}

async fn collect(app: &Router, owner: Uuid, query: &str) -> anyhow::Result<Vec<Uuid>> {
    let mut cursor = None;
    let mut ids = Vec::new();
    for _ in 0..30 {
        let suffix = cursor
            .as_ref()
            .map(|value| format!("&after={value}"))
            .unwrap_or_default();
        let (status, body) = send(
            app,
            Method::GET,
            &format!("/products?limit=2&{query}{suffix}"),
            None,
        )
        .await?;
        ensure!(
            status == StatusCode::OK,
            "Falla el listado: {status}: {body}"
        );
        let items = body["items"].as_array().context("Falta items")?;
        ensure!(items.len() <= 2, "No respeta el límite");
        for row in items {
            ensure!(
                row["user_id"] == owner.to_string(),
                "Fuga de productos de otro usuario"
            );
            let id = Uuid::parse_str(row["id"].as_str().context("Falta ID")?)?;
            ensure!(!ids.contains(&id), "Fila repetida entre páginas");
            ids.push(id);
        }
        if body["has_more"] == false {
            ensure!(body["next_cursor"].is_null(), "Cursor al final del listado");
            return Ok(ids);
        }
        ensure!(items.len() == 2, "Página intermedia incompleta");
        cursor = Some(
            body["next_cursor"]
                .as_str()
                .context("Falta cursor")?
                .to_owned(),
        );
    }
    anyhow::bail!("La paginación no termina")
}

async fn exercise(pool: &Pool) -> anyhow::Result<()> {
    let client = pool.get().await?;
    for (id, subject) in [(ALICE, "alice"), (BOB, "bob")] {
        client.execute("INSERT INTO users (id, first_name, last_name, email, auth_issuer, auth_subject) VALUES ($1, $2::text, '', $3, $4, $2::text)", &[&id, &subject, &format!("{subject}@example.test"), &"https://auth.example.test"]).await?;
    }
    let alice = app(pool, Some("alice"));
    let bob = app(pool, Some("bob"));
    let anonymous = app(pool, None);
    for (method, uri, body) in [
        (Method::GET, "/products".to_owned(), None),
        (
            Method::POST,
            "/products".to_owned(),
            Some(json!({"name":"Product", "description":"Description"})),
        ),
        (Method::DELETE, format!("/products/{}", Uuid::nil()), None),
    ] {
        ensure!(
            send(&anonymous, method, &uri, body).await?.0 == StatusCode::UNAUTHORIZED,
            "Un endpoint permite acceso sin usuario"
        );
    }
    ensure!(
        collect(&alice, ALICE, "sort=id&direction=desc")
            .await?
            .is_empty(),
        "Listado inicial no vacío"
    );
    let own = create(&alice, ALICE, " SharedName ", " Description ").await?;
    let foreign = create(&bob, BOB, "SharedName", "PRIVATE_B").await?;
    for name in ["Alpha", "Alpha", "Beta", "50%_real", "50XXfake"] {
        create(&alice, ALICE, name, "Description").await?;
    }
    create(&alice, ALICE, &"á".repeat(100), &"ñ".repeat(2000)).await?;

    // Las cuatro variantes SQL conservan el ámbito y desempatan nombres repetidos.
    for sort in ["id", "name"] {
        for direction in ["asc", "desc"] {
            let tie = if sort == "id" {
                String::new()
            } else {
                format!(", id {direction}")
            };
            let expected: Vec<Uuid> = client.query(&format!("SELECT id FROM products WHERE user_id = $1 ORDER BY {sort} {direction}{tie}"), &[&ALICE]).await?.iter().map(|row| row.get(0)).collect();
            ensure!(
                collect(&alice, ALICE, &format!("sort={sort}&direction={direction}")).await?
                    == expected,
                "Orden incorrecto: {sort} {direction}"
            );
        }
    }
    ensure!(
        collect(&bob, BOB, "sort=name&direction=asc").await? == vec![foreign],
        "No se aísla al segundo propietario"
    );
    let (status, flat) = send(
        &alice,
        Method::GET,
        "/products?limit=2&sort=name&direction=asc",
        None,
    )
    .await?;
    ensure!(status == StatusCode::OK, "Falla la ruta plana");
    let nested_path = format!("/users/{ALICE}/products?limit=2&sort=name&direction=asc");
    let (status, nested) = send(&alice, Method::GET, &nested_path, None).await?;
    ensure!(
        status == StatusCode::OK && nested == flat,
        "La ruta anidada no comparte listado y cursor"
    );
    let token = nested["next_cursor"]
        .as_str()
        .context("Falta cursor anidado")?;
    ensure!(
        send(
            &alice,
            Method::GET,
            &format!("{nested_path}&after={token}"),
            None
        )
        .await?
        .0 == StatusCode::OK,
        "No continúa la página anidada"
    );
    ensure!(
        send(&alice, Method::GET, &format!("/users/{BOB}/products"), None)
            .await?
            .0
            == StatusCode::NOT_FOUND,
        "El padre permite consultar productos ajenos"
    );
    ensure!(
        send(&anonymous, Method::GET, &nested_path, None).await?.0 == StatusCode::UNAUTHORIZED,
        "Ruta anidada pública"
    );
    let (status, user) = send(&alice, Method::GET, &format!("/users/{ALICE}"), None).await?;
    ensure!(
        status == StatusCode::OK && user["id"] == ALICE.to_string(),
        "El nesting rompe el endpoint de consulta de usuario"
    );
    ensure!(
        collect(&alice, ALICE, "sort=name&direction=desc&name=ALPHA")
            .await?
            .len()
            == 2,
        "El filtro no es case-insensitive"
    );
    ensure!(
        collect(&alice, ALICE, "name=%25_").await?.len() == 1,
        "Los filtros interpretan comodines"
    );

    for body in [
        json!({"name":"", "description":"Description"}),
        json!({"name":"Name", "description":" "}),
        json!({"name":"x".repeat(101), "description":"Description"}),
        json!({"name":"Name", "description":"x".repeat(2001)}),
        json!({"name":"Name", "description":"Description", "user_id": BOB}),
        json!({"name":"Name", "description":"Description", "owner_id": BOB}),
    ] {
        ensure!(
            send(&alice, Method::POST, "/products", Some(body)).await?.0
                == StatusCode::UNPROCESSABLE_ENTITY,
            "Entrada inválida admitida"
        );
    }
    for query in [
        format!("user_id={BOB}"),
        "sort=user_id".to_owned(),
        "sort=id%3BDROP%20TABLE%20products".to_owned(),
    ] {
        ensure!(
            send(&alice, Method::GET, &format!("/products?{query}"), None)
                .await?
                .0
                == StatusCode::BAD_REQUEST,
            "Campo de consulta no permitido"
        );
    }
    ensure!(
        send(&alice, Method::GET, "/products?name=%00", None)
            .await?
            .0
            == StatusCode::UNPROCESSABLE_ENTITY,
        "Un filtro con NUL llega a PostgreSQL"
    );

    let (_, first) = send(&alice, Method::GET, "/products?limit=1", None).await?;
    let cursor = first["next_cursor"].as_str().context("Falta cursor")?;
    let (status, body) = send(
        &bob,
        Method::GET,
        &format!("/products?limit=1&after={cursor}"),
        None,
    )
    .await?;
    ensure!(
        status == StatusCode::BAD_REQUEST && body["code"] == "invalid_cursor",
        "Un cursor puede reutilizarse entre usuarios"
    );
    let (_, users_page) = send(&alice, Method::GET, "/users?limit=1", None).await?;
    let users_cursor = users_page["next_cursor"]
        .as_str()
        .context("Falta cursor de usuarios")?;
    ensure!(
        send(
            &alice,
            Method::GET,
            &format!("/products?after={users_cursor}"),
            None
        )
        .await?
        .0 == StatusCode::BAD_REQUEST,
        "Se acepta cursor de otra entidad"
    );

    ensure!(
        send(
            &alice,
            Method::DELETE,
            &format!("/products/{foreign}"),
            None
        )
        .await?
        .0 == StatusCode::NOT_FOUND,
        "Se permite borrar productos ajenos"
    );
    ensure!(
        send(
            &alice,
            Method::DELETE,
            &format!("/products/{}", Uuid::nil()),
            None
        )
        .await?
        .0 == StatusCode::NOT_FOUND,
        "Se revela existencia en errores"
    );
    ensure!(
        send(&alice, Method::DELETE, &format!("/products/{own}"), None)
            .await?
            .0
            == StatusCode::NO_CONTENT,
        "No se permite borrar un producto propio"
    );
    ensure!(
        send(&alice, Method::DELETE, &format!("/products/{own}"), None)
            .await?
            .0
            == StatusCode::NOT_FOUND,
        "Borrado repetido incorrecto"
    );
    let foreign_still_exists: bool = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM products WHERE id = $1 AND user_id = $2)",
            &[&foreign, &BOB],
        )
        .await?
        .get(0);
    ensure!(foreign_still_exists, "El intento ajeno borró el producto");
    // El CRUD público traduce la FK RESTRICT a 409, sin borrar productos en cascada.
    let (status, body) = send(&alice, Method::DELETE, &format!("/users/{ALICE}"), None).await?;
    ensure!(
        status == StatusCode::CONFLICT && body["code"] == "user_has_products",
        "Borrar un usuario con productos debe devolver 409 user_has_products: {status} {body}"
    );
    ensure!(
        user_exists(pool, ALICE).await? && products_of(pool, ALICE).await? > 0,
        "No debe haber borrado en cascada a través del CRUD de usuarios"
    );
    drop(client);
    account_deletion(pool).await
}

async fn products_of(pool: &Pool, owner: Uuid) -> anyhow::Result<i64> {
    Ok(pool
        .get()
        .await?
        .query_one(
            "SELECT count(*) FROM products WHERE user_id = $1",
            &[&owner],
        )
        .await?
        .get(0))
}

async fn user_exists(pool: &Pool, id: Uuid) -> anyhow::Result<bool> {
    Ok(pool
        .get()
        .await?
        .query_one("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)", &[&id])
        .await?
        .get(0))
}

/// `DELETE /me` borra la cuenta y sus productos en una sola sentencia atómica.
async fn account_deletion(pool: &Pool) -> anyhow::Result<()> {
    let alice = app(pool, Some("alice"));
    let alice_products = products_of(pool, ALICE).await?;
    let bob_products = products_of(pool, BOB).await?;
    ensure!(
        alice_products > 0 && bob_products > 0,
        "El escenario necesita productos de ambos usuarios"
    );
    ensure!(
        send(&app(pool, None), Method::DELETE, "/me", None).await?.0 == StatusCode::UNAUTHORIZED,
        "La baja no exige autenticación"
    );

    // Si falla el borrado del usuario, los productos ya borrados por el CTE se deshacen.
    pool.get()
        .await?
        .batch_execute(&format!(
            "CREATE FUNCTION block_alice_deletion() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE EXCEPTION 'fallo simulado'; END $$;
             CREATE TRIGGER block_alice_deletion BEFORE DELETE ON users
             FOR EACH ROW WHEN (OLD.id = '{ALICE}') EXECUTE FUNCTION block_alice_deletion();"
        ))
        .await?;
    let (status, _) = send(&alice, Method::DELETE, "/me", None).await?;
    ensure!(
        status == StatusCode::INTERNAL_SERVER_ERROR,
        "Fallo no propagado: {status}"
    );
    ensure!(
        products_of(pool, ALICE).await? == alice_products && user_exists(pool, ALICE).await?,
        "Una baja fallida dejó la cuenta a medias"
    );
    pool.get()
        .await?
        .batch_execute(
            "DROP TRIGGER block_alice_deletion ON users; DROP FUNCTION block_alice_deletion();",
        )
        .await?;

    let (status, body) = send(&alice, Method::DELETE, "/me", None).await?;
    ensure!(
        status == StatusCode::NO_CONTENT,
        "Baja fallida: {status} {body}"
    );
    ensure!(
        !user_exists(pool, ALICE).await?,
        "La cuenta sigue existiendo"
    );
    ensure!(
        products_of(pool, ALICE).await? == 0,
        "Quedan productos de la cuenta"
    );
    ensure!(
        products_of(pool, BOB).await? == bob_products && user_exists(pool, BOB).await?,
        "La baja afectó a otra cuenta"
    );
    // Sin perfil en la identidad no se reaprovisiona: queda sin usuario local.
    ensure!(
        send(&alice, Method::DELETE, "/me", None).await?.0 == StatusCode::FORBIDDEN,
        "Una identidad sin cuenta local no debe poder repetir la baja"
    );
    Ok(())
}

#[tokio::test]
#[ignore = "Requiere TEST_DATABASE_URL de PostgreSQL 18 y permiso CREATE SCHEMA"]
async fn postgres_products_owner_isolation_and_pagination() -> anyhow::Result<()> {
    let url = std::env::var("TEST_DATABASE_URL").context("Define TEST_DATABASE_URL")?;
    let (admin, connection) = tokio_postgres::connect(&url, NoTls).await?;
    let task = tokio::spawn(connection);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let schema = format!("products_test_{unique}");
    admin
        .batch_execute(&format!("CREATE SCHEMA {schema}"))
        .await?;
    let mut config: tokio_postgres::Config = url.parse()?;
    config.options(format!("-c search_path={schema}"));
    let pool = Pool::builder(Manager::new(config, NoTls))
        .max_size(4)
        .build()?;
    let result = async {
        pool.get()
            .await?
            .batch_execute(include_str!("../../sql/schema/schema.sql"))
            .await?;
        exercise(&pool).await
    }
    .await;
    pool.close();
    let cleanup = admin
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await;
    drop(admin);
    task.await??;
    cleanup?;
    result
}
