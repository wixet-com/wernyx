//! Pruebas reales en un esquema temporal, sin modificar las tablas existentes.
//! TEST_DATABASE_URL=postgres://... cargo test postgres_cursor -- --ignored

use anyhow::{Context, ensure};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use deadpool_postgres::{Manager, Pool};
use serde_json::Value;
use tokio_postgres::NoTls;
use tower::ServiceExt;
use uuid::Uuid;

use super::{PostgresUserRepository, UserMetrics};
use crate::modules::users::{domain::repository::UserRepository, router};
use wx_api::auth::{AuthIdentity, AuthProfile, AuthService, AuthenticationProvider, UserResolver};
use wx_api::http::ApiError;
use wx_api::metrics::testing::TestMetrics;

struct FixedIdentity(AuthIdentity);

impl AuthenticationProvider for FixedIdentity {
    async fn authenticate(
        &self,
        _: &axum::http::request::Parts,
    ) -> Result<Option<AuthIdentity>, ApiError> {
        Ok(Some(self.0.clone()))
    }
}

async fn exercise_identity(repository: &PostgresUserRepository, pool: &Pool) -> anyhow::Result<()> {
    let client = pool.get().await?;
    let identity = AuthIdentity {
        issuer: "https://auth.example.test".into(),
        subject: "external-user-1".into(),
        profile: None,
    };
    ensure!(
        repository.resolve(&identity).await?.is_none(),
        "Sin perfil completo no debe crear ni vincular cuentas"
    );
    client
        .execute(
            "UPDATE users SET email = $1, auth_issuer = $2, auth_subject = $3 WHERE id = $4",
            &[
                &"local@example.test",
                &identity.issuer,
                &identity.subject,
                &Uuid::from_u128(1),
            ],
        )
        .await?;
    let hydrated = repository
        .resolve(&identity)
        .await?
        .context("Falta usuario vinculado")?;
    ensure!(
        hydrated.id == Uuid::from_u128(1)
            && hydrated.email == "local@example.test"
            && hydrated.first_name == "Ana",
        "Usuario local no hidratado"
    );
    let other_issuer = AuthIdentity {
        issuer: "https://other.example.test".into(),
        subject: identity.subject.clone(),
        profile: None,
    };
    ensure!(
        repository.resolve(&other_issuer).await?.is_none(),
        "El subject no es global entre issuers"
    );
    let hostile = AuthIdentity {
        issuer: identity.issuer.clone(),
        subject: "' OR TRUE --".into(),
        profile: None,
    };
    ensure!(
        repository.resolve(&hostile).await?.is_none(),
        "La identidad debe enlazarse por parámetros exactos"
    );
    let duplicate = client
        .execute(
            "UPDATE users SET email = $1, auth_issuer = $2, auth_subject = $3 WHERE id = $4",
            &[
                &"local@example.test",
                &identity.issuer,
                &identity.subject,
                &Uuid::from_u128(2),
            ],
        )
        .await;
    ensure!(
        duplicate.is_err(),
        "El enlace issuer/subject debe ser único"
    );

    let (app, _) = router::router(
        repository.clone(),
        wx_api::pagination::CursorSigner::from_key([9; 32]),
    );
    let app = app.layer(axum::Extension(AuthService::new(
        FixedIdentity(identity),
        repository.clone(),
    )));
    let response = app
        .oneshot(Request::builder().uri("/me").body(Body::empty())?)
        .await?;
    ensure!(
        response.status().is_success(),
        "Falla CurrentUser con repositorio PostgreSQL"
    );
    let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
    ensure!(
        body["id"] == Uuid::from_u128(1).to_string() && body["email"] == "local@example.test",
        "La identidad no devuelve el perfil local"
    );
    Ok(())
}

async fn exercise_provisioning(
    repository: &PostgresUserRepository,
    pool: &Pool,
    metrics: &TestMetrics,
) -> anyhow::Result<()> {
    let client = pool.get().await?;
    let identity = AuthIdentity {
        issuer: "https://auth.example.test".into(),
        subject: "auto-provisioned".into(),
        // Coincide con el email de un usuario anterior: no debe vincularse por él.
        profile: Some(AuthProfile {
            name: "Nombre completo".into(),
            email: "local@example.test".into(),
        }),
    };
    let (app, _) = router::router(
        repository.clone(),
        wx_api::pagination::CursorSigner::from_key([9; 32]),
    );
    let response = app
        .layer(axum::Extension(AuthService::new(
            FixedIdentity(identity.clone()),
            repository.clone(),
        )))
        .oneshot(Request::builder().uri("/me").body(Body::empty())?)
        .await?;
    ensure!(
        response.status().is_success(),
        "CurrentUser no aprovisiona la identidad nueva"
    );
    ensure!(
        metrics.total("users.provisioned") == 1.0,
        "El alta automática debe registrar users.provisioned"
    );
    let body: Value = serde_json::from_slice(&to_bytes(response.into_body(), 4096).await?)?;
    let id = Uuid::parse_str(body["id"].as_str().context("Falta id del alta")?)?;
    ensure!(
        id.get_version_num() == 7 && id != Uuid::from_u128(1),
        "Debe generar un UUIDv7 independiente, sin vincular por email"
    );
    ensure!(
        body["first_name"] == "Nombre completo"
            && body["last_name"] == ""
            && body["email"] == "local@example.test",
        "No se ha aplicado el mapeo de name/email"
    );
    let public = repository
        .find_by_id(id)
        .await?
        .context("Falta usuario creado")?;
    ensure!(
        public.name == "Nombre completo",
        "El nombre no debe acabar en un espacio cuando no hay apellidos"
    );

    let mut changed = identity.clone();
    changed.profile = Some(AuthProfile {
        name: "Otro nombre".into(),
        email: "new@example.test".into(),
    });
    let existing = repository
        .resolve(&changed)
        .await?
        .context("Falta usuario existente")?;
    ensure!(
        existing.id == id
            && existing.first_name == "Nombre completo"
            && existing.email == "local@example.test",
        "El token no debe sobrescribir el perfil existente"
    );
    changed.profile = None;
    ensure!(
        repository.resolve(&changed).await?.is_some(),
        "Una identidad vinculada no requiere volver a aportar perfil"
    );
    ensure!(
        metrics.total("users.provisioned") == 1.0,
        "Resolver una cuenta existente no es un alta"
    );

    let mut other = identity;
    other.issuer = "https://other.example.test".into();
    let distinct = repository
        .resolve(&other)
        .await?
        .context("Falta alta en otro issuer")?;
    ensure!(
        distinct.id != id,
        "No debe compartir cuenta entre emisores con el mismo subject"
    );

    // Todas las peticiones concurrentes deben obtener la misma cuenta y el perfil ganador.
    let mut tasks = Vec::new();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(12));
    for index in 0..12 {
        let repository = repository.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            let identity = AuthIdentity {
                issuer: "https://auth.example.test".into(),
                subject: "concurrent-provision".into(),
                profile: Some(AuthProfile {
                    name: format!("Concurrent {index}"),
                    email: format!("concurrent{index}@example.test"),
                }),
            };
            barrier.wait().await;
            repository
                .resolve(&identity)
                .await?
                .context("Falta alta concurrente")
        }));
    }
    let mut winner = None;
    for task in tasks {
        let user = task.await??;
        let profile = (user.id, user.first_name, user.email);
        if let Some(winner) = &winner {
            ensure!(
                &profile == winner,
                "El alta concurrente duplica o sobrescribe el perfil ganador"
            );
        } else {
            winner = Some(profile);
        }
    }
    let count: i64 = client
        .query_one(
            "SELECT count(*) FROM users WHERE auth_issuer = $1 AND auth_subject = $2",
            &[&"https://auth.example.test", &"concurrent-provision"],
        )
        .await?
        .get(0);
    ensure!(count == 1, "Más de un usuario por identidad");
    // Otro issuer (1) y la carrera de 12 peticiones (1): solo la sentencia ganadora cuenta.
    ensure!(
        metrics.total("users.provisioned") == 3.0,
        "Un alta concurrente debe contarse una sola vez"
    );
    // La carrera no siempre llega al INSERT: se comprueba directamente que la sentencia
    // perdedora devuelve `inserted = false`, que es lo que evita contarla.
    for (subject, expected) in [("flag-new", true), ("flag-new", false)] {
        let inserted = database::queries::users::provision_user_by_identity()
            .bind(
                &client,
                &"Nombre",
                &"flag@example.test",
                &"https://auth.example.test",
                &subject,
            )
            .map(|row| row.inserted)
            .one()
            .await?;
        ensure!(
            inserted == expected,
            "inserted debe distinguir el alta de la fila existente"
        );
    }

    // Varios apellidos vacíos no deben romper la continuación por last_name.
    for direction in ["asc", "desc"] {
        let ids = collect_pages(
            repository,
            &format!("first_name=Concurrent&sort=last_name&direction={direction}"),
        )
        .await?;
        ensure!(ids.len() == 1, "Falla paginación del apellido vacío");
        let ids =
            collect_pages(repository, &format!("sort=last_name&direction={direction}")).await?;
        ensure!(
            ids.contains(&id) && ids.contains(&distinct.id),
            "Falla navegación con varios apellidos vacíos"
        );
    }
    Ok(())
}

async fn page(repository: &PostgresUserRepository, query: &str) -> anyhow::Result<Value> {
    let (app, _) = router::router(
        repository.clone(),
        wx_api::pagination::CursorSigner::from_key([9; 32]),
    );
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/users?{query}"))
                .body(Body::empty())?,
        )
        .await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
    let body: Value = serde_json::from_slice(&bytes)?;
    ensure!(status.is_success(), "{query}: {status}: {body}");
    Ok(body)
}

async fn collect_pages(
    repository: &PostgresUserRepository,
    query: &str,
) -> anyhow::Result<Vec<Uuid>> {
    let mut after = None;
    let mut ids = Vec::new();
    for _ in 0..20 {
        let suffix = after
            .as_ref()
            .map(|cursor| format!("&after={cursor}"))
            .unwrap_or_default();
        let body = page(repository, &format!("limit=2&{query}{suffix}")).await?;
        let items = body["items"].as_array().context("items no es un array")?;
        ensure!(items.len() <= 2, "El límite no se respeta");
        for item in items {
            let id = Uuid::parse_str(item["id"].as_str().context("Falta id")?)?;
            ensure!(!ids.contains(&id), "Usuario repetido entre páginas: {id}");
            ids.push(id);
        }
        if body["has_more"] == false {
            ensure!(
                body["next_cursor"].is_null(),
                "La última página no debe tener cursor"
            );
            return Ok(ids);
        }
        ensure!(items.len() == 2, "Página intermedia incompleta");
        after = Some(
            body["next_cursor"]
                .as_str()
                .context("Falta cursor")?
                .to_owned(),
        );
    }
    anyhow::bail!("La paginación no termina")
}

async fn exercise(
    repository: &PostgresUserRepository,
    pool: &Pool,
    metrics: &TestMetrics,
) -> anyhow::Result<()> {
    let client = pool.get().await?;
    for (index, (first_name, last_name)) in [
        ("Ana", "García"),
        ("Ana", "García"),
        ("Ana", "López"),
        ("ana", "Pérez"),
        ("Luis", "García"),
        ("50%_Ana", "Literal"),
        ("50XXAna", "Literal"),
        ("Zoe", "Final"),
    ]
    .into_iter()
    .enumerate()
    {
        client
            .execute(
                "INSERT INTO users (id, first_name, last_name) VALUES ($1, $2, $3)",
                &[&Uuid::from_u128(index as u128 + 1), &first_name, &last_name],
            )
            .await?;
    }
    exercise_identity(repository, pool).await?;
    // Comparar las seis variantes con el orden de PostgreSQL, incluida su collation.
    for sort in ["id", "first_name", "last_name"] {
        for direction in ["asc", "desc"] {
            let query = format!("sort={sort}&direction={direction}");
            let tie_breaker = if sort == "id" {
                String::new()
            } else {
                format!(", id {direction}")
            };
            let expected: Vec<Uuid> = client
                .query(
                    &format!("SELECT id FROM users ORDER BY {sort} {direction}{tie_breaker}"),
                    &[],
                )
                .await?
                .iter()
                .map(|row| row.get(0))
                .collect();
            let actual = collect_pages(repository, &query).await?;
            ensure!(
                actual == expected,
                "Orden o cursor incorrecto: {query}: {actual:?} != {expected:?}"
            );
        }
    }
    ensure!(
        collect_pages(
            repository,
            "sort=id&direction=asc&first_name=ANA&last_name=gar"
        )
        .await?
            == vec![Uuid::from_u128(1), Uuid::from_u128(2)],
        "Los filtros deben combinarse con AND y ser case-insensitive"
    );
    ensure!(
        collect_pages(repository, "first_name=0%25_&sort=last_name&direction=desc").await?
            == vec![Uuid::from_u128(6)],
        "Porcentaje y guion bajo deben ser literales"
    );
    ensure!(
        collect_pages(repository, "first_name=Inexistente")
            .await?
            .is_empty(),
        "Filtro sin resultados"
    );
    let filtered =
        collect_pages(repository, "first_name=ana&sort=first_name&direction=desc").await?;
    ensure!(
        filtered.len() == 6,
        "El filtro debe mantenerse durante toda la navegación"
    );

    // El cursor no depende de que la fila ancla siga existiendo.
    let first = page(repository, "limit=2&sort=id&direction=asc").await?;
    let token = first["next_cursor"]
        .as_str()
        .context("Falta cursor inicial")?;
    client
        .execute(
            "DELETE FROM users WHERE id = $1 OR id = $2",
            &[&Uuid::from_u128(2), &Uuid::from_u128(3)],
        )
        .await?;
    for id in [0_u128, 9] {
        client
            .execute(
                "INSERT INTO users (id, first_name, last_name) VALUES ($1, 'Nuevo', 'Usuario')",
                &[&Uuid::from_u128(id)],
            )
            .await?;
    }
    let next = page(
        repository,
        &format!("limit=2&sort=id&direction=asc&after={token}"),
    )
    .await?;
    ensure!(
        next["items"][0]["id"] == Uuid::from_u128(4).to_string(),
        "El borrado del ancla altera el cursor"
    );
    ensure!(
        next["items"][1]["id"] == Uuid::from_u128(5).to_string(),
        "OFFSET o salto incorrecto"
    );
    // Recorrer desde la posición inicial original no debe incorporar el nuevo ID anterior.
    let mut token = token.to_owned();
    let mut remaining = Vec::new();
    loop {
        let body = page(
            repository,
            &format!("limit=2&sort=id&direction=asc&after={token}"),
        )
        .await?;
        for item in body["items"].as_array().context("Falta items")? {
            remaining.push(Uuid::parse_str(item["id"].as_str().context("Falta id")?)?);
        }
        if body["has_more"] == false {
            break;
        }
        token = body["next_cursor"]
            .as_str()
            .context("Falta cursor")?
            .to_owned();
    }
    ensure!(
        remaining == (4..=9).map(Uuid::from_u128).collect::<Vec<_>>(),
        "Inserciones/borrados provocan saltos o duplicados"
    );
    exercise_provisioning(repository, pool, metrics).await?;
    exercise_search_fallback(repository, pool).await
}

/// Más filas que `SEARCH_SCAN_BUDGET` delante de las coincidencias: el recorrido ordenado
/// agota el presupuesto y la página sale del índice de trigramas. El resultado debe ser
/// idéntico al de la consulta de referencia en todas las variantes y páginas.
async fn exercise_search_fallback(
    repository: &PostgresUserRepository,
    pool: &Pool,
) -> anyhow::Result<()> {
    let client = pool.get().await?;
    let filler = i32::try_from(wx_api::pagination::SEARCH_SCAN_BUDGET)? + 500;
    client
        .execute(
            "INSERT INTO users (first_name, last_name)
             SELECT 'Relleno ' || g, 'Apellido ' || g FROM generate_series(1, $1) g",
            &[&filler],
        )
        .await?;
    // Coincidencias raras al final del orden ascendente de cada campo (y de los UUIDv7).
    client
        .batch_execute(
            "INSERT INTO users (first_name, last_name)
             SELECT 'Zz zafiro ' || g, 'Zz final ' || g FROM generate_series(1, 5) g",
        )
        .await?;
    for (filters, condition) in [
        (
            "first_name=zafiro",
            "strpos(lower(first_name), 'zafiro') > 0",
        ),
        ("last_name=final", "strpos(lower(last_name), 'final') > 0"),
        (
            "first_name=zafiro&last_name=final",
            "strpos(lower(first_name), 'zafiro') > 0 AND strpos(lower(last_name), 'final') > 0",
        ),
    ] {
        for sort in ["id", "first_name", "last_name"] {
            for direction in ["asc", "desc"] {
                let tie_breaker = if sort == "id" {
                    String::new()
                } else {
                    format!(", id {direction}")
                };
                let expected: Vec<Uuid> = client
                    .query(
                        &format!(
                            "SELECT id FROM users WHERE {condition} \
                             ORDER BY {sort} {direction}{tie_breaker}"
                        ),
                        &[],
                    )
                    .await?
                    .iter()
                    .map(|row| row.get(0))
                    .collect();
                let query = format!("{filters}&sort={sort}&direction={direction}");
                let actual = collect_pages(repository, &query).await?;
                ensure!(
                    !expected.is_empty() && actual == expected,
                    "Búsqueda con respaldo de trigramas incorrecta: {query}: {actual:?} != {expected:?}"
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
#[ignore = "Requiere TEST_DATABASE_URL de PostgreSQL 18 con permiso CREATE SCHEMA"]
async fn postgres_cursor_pagination_and_filters() -> anyhow::Result<()> {
    let url = std::env::var("TEST_DATABASE_URL").context("Define TEST_DATABASE_URL")?;
    let (admin, connection) = tokio_postgres::connect(&url, NoTls).await?;
    let connection_task = tokio::spawn(connection);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let schema = format!("pagination_test_{unique}");
    admin
        .batch_execute(&format!("CREATE SCHEMA {schema}"))
        .await?;
    let mut config: tokio_postgres::Config = url.parse()?;
    config.options(format!("-c search_path={schema}"));
    let pool = Pool::builder(Manager::new(config, NoTls))
        .max_size(4)
        .build()?;
    let metrics = TestMetrics::new();
    let repository = PostgresUserRepository::new(pool.clone(), UserMetrics::new(&metrics.meter()));
    let result = async {
        pool.get()
            .await?
            .batch_execute(include_str!("../../../../sql/schema/schema.sql"))
            .await?;
        exercise(&repository, &pool, &metrics).await
    }
    .await;
    pool.close();
    let cleanup = admin
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await;
    drop(admin);
    connection_task.await??;
    cleanup?;
    result
}
