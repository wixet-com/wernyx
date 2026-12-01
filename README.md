# wx-api — Wixet API

Biblioteca interna reutilizable para backends Axum. El nombre del paquete Cargo es `wx-api`; en Rust se importa como `wx_api`. No depende de los módulos de una aplicación ni de sus consultas generadas por Cornucopia.

## Responsabilidades

- Configuración común y ejecución HTTP o Lambda mediante `run(components, build_app)`.
- Componentes opcionales declarados en el `main` (pool PostgreSQL, firmante de cursores, autenticación), comprobados en compilación y configurables por entorno o desde código.
- Logs estructurados con capas de `tracing` adicionales de la aplicación (`Components::tracing_layer`).
- Contratos de identidad, providers y extractores de usuario hidratado.
- Validación y errores HTTP (`503` si PostgreSQL no está disponible, logs sin datos de filas, backtrace opcional), normalizadores de entrada y OpenAPI.
- Paginación keyset y cursores HMAC.

Cada aplicación aporta modelos, casos de uso, repositorios concretos, consultas, esquema de base de datos, autorización y resolver de usuarios locales. El `main` declara los componentes que usa:

```rust,ignore
wx_api::run(Components::new().database().cursors().auth(), bootstrap::build_app).await
```

`run` devuelve [`wx_api::Error`](docs/errors.md), que el `main` puede devolver tal cual (`async fn main() -> Result<(), wx_api::Error>`). Su `build_app` recibe `Resources<Database, Cursors, Auth>` y devuelve `anyhow::Result<Application>`; si pide un componente no declarado, no compila. `resources.auth_service(resolver).await?` construye el servicio de autenticación configurado con el resolver propio, que se guarda en el estado de los routers protegidos. `Application::new(router, openapi)` recibe la composición; `into_router()` permite probarla sin abrir un listener.

Los crates cuyos tipos aparecen en la API pública se reexportan: `wx_api::axum`, `utoipa`, `validator`, `uuid`, `deadpool_postgres`, `tokio_postgres`, `opentelemetry`, `tracing_subscriber` y `anyhow`, y `schemars` con la feature `mcp`. Axum se importa desde `wx_api::axum`. utoipa, validator y schemars se declaran además como dependencias directas porque sus derives las necesitan, siempre con la misma versión que `wx-api`. Subir la versión mayor de un crate reexportado es un cambio incompatible de `wx-api`. Ver [Estructura y composición](docs/application-structure.md), «Dependencias de la API pública».

## Features

Las features predeterminadas están vacías. Un servicio que declara `.auth()` exige seleccionar un provider compilado y configurar `AUTH_PROVIDER`; no hay fallback anónimo.

| Feature | Función |
|---|---|
| `auth-jwt` | Verificador JWT/JWKS genérico: EdDSA, RS256 o ES256, uno fijado por configuración |
| `auth-better-auth-jwt` | Preset de Better Auth (EdDSA/Ed25519); incluye `auth-jwt` |
| `auth-cognito` | Preset de Amazon Cognito (RS256, access o ID tokens); incluye `auth-jwt` |
| `runtime-lambda` | Añadir el runtime de Lambda; el servidor HTTP sigue disponible y el runtime se elige al arrancar |
| `mcp` | Servidor MCP en `/mcp` con autorización OAuth y tools de solo lectura; requiere un verificador JWT compilado |

Las features solo añaden capacidades. `run` usa Lambda cuando existe `AWS_LAMBDA_RUNTIME_API` (o `WX_RUNTIME=lambda`) y servidor HTTP en otro caso (o con `WX_RUNTIME=http`). La aplicación de referencia (`wx-api-example`) conserva esas features y las reenvía a la biblioteca. Para verificar un JWT directamente dentro de Lambda se combina `runtime-lambda` con la feature del verificador. Un provider propio implementa `AuthenticationProvider` y se construye en `build_app`; ver la guía de autenticación.

## Configuración y validación

La documentación canónica de la biblioteca está dentro del paquete:

- [Componentes: declarar en `main`, usar en `build_app`](docs/components.md).
- [Configuración, features, TLS y arranque](docs/configuration.md).
- [Autenticación e identidad](docs/authentication.md).
- [Paginación y cursores HMAC](docs/pagination.md).
- [Estructura y composición de aplicaciones](docs/application-structure.md).
- [Servidor MCP con OAuth](docs/mcp.md).
- [Ejemplo mínimo compilable](examples/minimal.rs).
- Ejemplos ejecutables con [Better Auth](examples/better_auth.rs) y [Amazon Cognito](examples/cognito.rs): configuración del emisor, variables, obtención del token y petición.

Las mismas guías aparecen en rustdoc, bajo `wx_api::guides`, junto a los tipos y funciones públicos. `.env` no se carga automáticamente. TLS PostgreSQL solo se activa con `sslmode=require`; sin ese parámetro o con `disable`, no hay TLS.

```sh
cargo check -p wx-api --no-default-features
cargo test -p wx-api --all-features
cargo clippy -p wx-api --all-targets --all-features -- -D warnings
cargo doc -p wx-api --all-features --no-deps --open
cargo check -p wx-api --example minimal --features auth-better-auth-jwt
```

El ejemplo permite ver la composición sin copiar entidades de otra aplicación. Su resolver devuelve `None` deliberadamente; con identidad válida, `/me` devuelve `403` hasta aportar una resolución local real. OpenAPI declara `/me` y su seguridad; `/health` y `/health/ready` los aporta el core. No incluye almacenamiento ni aprovisionamiento de cuentas de producción.

## Versionado

`wx-api` sigue versionado semántico con la regla de Cargo para `0.x`: un cambio incompatible sube la versión menor (0.1 → 0.2) y uno compatible, la de parche (0.2.0 → 0.2.1). Los cambios de cada versión, con cómo migrar, están en [CHANGELOG.md](CHANGELOG.md). La MSRV es la de `rust-version` en `Cargo.toml` (Rust 1.89).

El contrato no es solo la API de Rust. Es incompatible:

| Contrato | Ejemplo |
|---|---|
| API Rust | Quitar o renombrar un elemento público, añadir un parámetro, añadir una variante a un enum sin `#[non_exhaustive]` |
| Features | Quitar una feature o cambiar lo que activa |
| Variables de entorno | Renombrar una variable, volverla obligatoria o cambiar su valor por defecto |
| HTTP | Cambiar el JSON de error, un `code` o un código de estado |
| Métricas | Renombrar una métrica o un atributo (rompe dashboards y alarmas) |
| Crates reexportados | Subir la versión mayor (o la menor en `0.x`) de `axum`, `utoipa`, `validator`, `uuid`, `deadpool_postgres`, `tokio_postgres`, `opentelemetry`, `tracing_subscriber`, `anyhow` o `schemars` (con `mcp`) |
| MSRV | Subir `rust-version` |

Los enums y structs que pueden crecer (errores, DTO de salida, configuraciones) son `#[non_exhaustive]`: añadirles variantes o campos no rompe. Los conjuntos cerrados (`SortDirection`, `Isolation`, `CognitoTokenUse`) y los extractores que se desestructuran (`CurrentUser(user)`, `ValidatedJson(input)`) no lo son.

### Comprobaciones antes de una versión

El `justfile` de la raíz las agrupa; `just release-check` las ejecuta todas:

| Receta | Qué comprueba |
|---|---|
| `just check` | Formato, clippy con y sin features, pruebas |
| `just features` | Clippy en cada combinación de features de `wx-api` ([cargo-hack](https://github.com/taiki-e/cargo-hack) `--feature-powerset`): las features deben ser aditivas |
| `just msrv` | Pruebas con el toolchain de `rust-version` |
| `just docs` | Rustdoc sin avisos y empaquetado |
| `just semver` | API pública frente a la última etiqueta `wx-api-v*` ([cargo-semver-checks](https://github.com/obi1kenobi/cargo-semver-checks)): falla si la versión no sube lo suficiente |
| `just test-postgres` | Pruebas ignoradas contra un PostgreSQL 18 desechable en Docker |
| `just changelog` | El CHANGELOG tiene la sección fechada de la versión de `Cargo.toml` |

cargo-semver-checks solo ve la forma de la API de Rust. Los cambios de comportamiento, variables de entorno, HTTP o métricas se revisan a mano contra la tabla anterior. Para publicar:

1. Renombrar «Sin publicar» en el CHANGELOG a `[x.y.z] - AAAA-MM-DD` y comprobar que `version` en `Cargo.toml` coincide.
2. Ejecutar `just release-check`.
3. Hacer commit y etiquetar con `git tag wx-api-vx.y.z`.

Cada aplicación fija la versión con la etiqueta (`wx-api = { git = "…", tag = "wx-api-v0.2.0" }`) y la actualiza cuando quiere, leyendo el CHANGELOG.

## Distribución de la documentación

`docs/`, `README.md`, `CHANGELOG.md` y `examples/` se incluyen en el paquete Cargo. Rustdoc incorpora las guías mediante `include_str!`; no necesita los archivos del repositorio de una aplicación. La metadata de docs.rs habilita todas las features para documentar las interfaces disponibles.

Por ahora se utiliza mediante dependencia local: la aplicación de referencia, `wx-api-example`, es un repositorio aparte que se clona junto a este y declara `wx-api = { path = "../wx-api" }`. No se ha publicado en crates.io ni desplegado documentación en docs.rs. La documentación específica de cada aplicación debe enlazar estas guías sin mantener copias. No registrar credenciales, tokens, claves HMAC ni URLs de conexión completas.
