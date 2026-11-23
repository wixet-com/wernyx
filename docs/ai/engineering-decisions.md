# Arquitectura de esta aplicación

## Guías compartidas

Las convenciones reutilizables y la interfaz pública del core tienen su documentación canónica dentro de `wx-api`:

- [Estructura y composición de aplicaciones](../../crates/wx-api/docs/application-structure.md).
- [Configuración y arranque](../../crates/wx-api/docs/configuration.md).
- [Autenticación](../../crates/wx-api/docs/authentication.md).
- [Paginación](../../crates/wx-api/docs/pagination.md).

Las guías se empaquetan con la biblioteca y aparecen en `wx_api::guides` al generar rustdoc. No mantener copias completas aquí. Este documento concreta cómo se aplican al backend del workspace.

## Paquetes y composición

- `crates/wx-api/`: core reutilizable, sin dependencia de los módulos ni del SQL de esta aplicación. Las features del binario reenvían las de la biblioteca. Reexporta los crates de su API pública: la aplicación usa `wx_api::axum` sin dependencia directa, y `tests/architecture.rs` exige una sola versión de cada crate reexportado en `Cargo.lock`.
- `crates/database/`: crate generado por Cornucopia; no editar manualmente.
- `src/bootstrap/mod.rs`: `build_app(AppResources)` (`Resources<Database, Cursors, Auth>`) crea los repositorios concretos de usuarios/productos, aporta el resolver de usuarios locales pasa `AuthService` a cada router y combina routers/OpenAPI.
- `src/main.rs`: llama a `wx_api::run(Components::new().database().cursors().auth(), bootstrap::build_app)`; declarar ahí un componente es la única forma de recibirlo en `build_app`. `run` lee del entorno la configuración de lo declarado (lista en el comentario de `main` y en el README, «De dónde sale la configuración»). Si un valor tuviera que venir de un gestor de secretos, se cambia la declaración por `database_with(DatabaseConfig)` o `cursors_with(CursorSigner)`, sin cambiar `build_app` ni usar `set_var`.
- Puntos de extensión del core: configuración desde código (`database_with`, `cursors_with`), pool configurable (`DATABASE_POOL_MAX_SIZE`, `DATABASE_POOL_TIMEOUT_SECONDS`; 2 conexiones por defecto en Lambda) y capas de `tracing` (`Components::tracing_layer`). No hay registro de plugins ni ganchos alrededor de las capas HTTP del core: CORS, identificador de petición, captura de pánicos y límite de tiempo quedan en un orden fijo. Los mensajes de error siguen fijos en español; el contrato es `code` (decisión en `wx_api::guides::errors`).
- `sql/schema/schema.sql`: estado deseado del esquema, aplicado con pg-schema-diff; no hay migraciones. `sql/queries/`: consultas de Cornucopia. Ver [Esquema de base de datos](database-schema.md).

La extracción es real: el core se compila y prueba con `cargo check -p wx-api --no-default-features` y `cargo test -p wx-api --all-features`, sin necesitar compilar los módulos del binario. No hay biblioteca publicada en un registro.

## Estructura estándar de un módulo

Seguir la [plantilla y responsabilidades de wx-api](../../crates/wx-api/docs/application-structure.md#estructura-estándar-de-un-módulo). Usuarios y productos son las referencias locales:

- `domain/model.rs`: modelos, compartidos con la salida cuando corresponde.
- `domain/repository.rs` y `domain/repository/pagination.rs`: contratos y especificaciones, sin pool ni tipos Cornucopia.
- `application/use_cases.rs`: métodos de caso de uso; no delegan a `execute` junto al handler.
- `infrastructure/postgres_repository.rs`: adaptación a PostgreSQL y mapeo de resultados.
- `features/<operacion>.rs`: DTO y handler HTTP; `router.rs` registra las operaciones.

No modificar el runtime genérico para registrar otra entidad. Si un archivo de aplicación crece, distribuir su implementación dentro de la misma capa, sin añadir otro salto al flujo.

## Contratos de este backend

- PostgreSQL 18 o superior; entidades nuevas con UUIDv7 generado por la base y FKs UUID. No convertir identificadores existentes sin un procedimiento por fases acordado. Usar `Uuid` directamente, sin newtypes por entidad salvo necesidad concreta.
- SQL parametrizado con Cornucopia; selección cerrada de órdenes/filtros. Las consultas preparan proyecciones por operación; no introducir un ORM ni un CRUD universal sin un cambio de requisitos acordado.
- La entrada se normaliza y valida en HTTP; las conversiones al caso de uso solo mueven datos. Los casos de uso aplican autorización, y SQL mantiene el aislamiento y la integridad de forma atómica.
- Crear, listar y borrar productos exige usuario hidratado; el propietario nunca proviene del cliente. La relación usa `ON DELETE RESTRICT`; su violación desde `DELETE /users/{id}` se traduce a `409 user_has_products` mediante `wx_api::database::violated_constraint` sobre la restricción nombrada `products_user_id_fkey` (referencia de conflictos de `wx_api::guides::errors`).
- Atomicidad según la [guía de transacciones de wx-api](../../crates/wx-api/docs/transactions.md). La baja de cuenta (`DELETE /me`) pertenece a `users`: su consulta `delete_account` borra productos y usuario en una sola sentencia con CTE, sin transacción explícita. Ninguna operación de esta aplicación necesita todavía `database::transaction`.
- Errores: `wx-api` define con `thiserror` los que origina (`wx_api::Error` al arrancar, `ConfigError`, `TransactionError`) y transporta como `anyhow::Error` los técnicos de la aplicación, cuyos tipos no conoce: los repositorios solo los propagan y la frontera responde `500`, o `503 service_unavailable` si PostgreSQL no está disponible. Los resultados que el cliente distingue se modelan como enums del dominio, no como errores. Los logs omiten `DETAIL`/`HINT` de PostgreSQL. Ver [errores de wx-api](../../crates/wx-api/docs/errors.md).
- Los CRUD públicos de usuarios son ejemplos, no una política de gestión de cuentas lista para producción. El resolver puede aprovisionar perfiles verificados sin vincular por email; consultar la nota local de autenticación.

## Comprobaciones

El `justfile` agrupa las comprobaciones: `just check` (formato, clippy y pruebas), `just features` (cada combinación de features), `just test-postgres` (pruebas ignoradas contra un PostgreSQL 18 desechable en Docker) y `just release-check` antes de etiquetar una versión de `wx-api` (ver «Versionado» en `crates/wx-api/README.md`). Equivalen a:

```sh
cargo fmt --all -- --check
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
TEST_DATABASE_URL='postgres://...' cargo test postgres_cursor -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test postgres_products -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test postgres_list_query_plans -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test -p wx-api --all-features postgres_transaction -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test --test schema_tooling -- --ignored
```

`cargo test` incluye `tests/architecture.rs`, que convierte en pruebas las reglas mecánicas de `AGENTS.md`. Si una regla cambia por acuerdo, cambiar a la vez el documento y la prueba.

Los módulos siguen fuera del commit inicial por decisión del proyecto; no descartarlos ni añadirlos a commits sin indicación. Las pruebas de base requieren un entorno aislado, no la base real de producción.

Las políticas específicas de [recursos anidados](nested-resources.md), [identidad local](authentication.md), [listados](pagination.md) y [evaluación de agentes](model-evaluation.md) permanecen junto a esta aplicación. Las reflexiones personales y el relato del proceso se documentan fuera del repositorio de código.
