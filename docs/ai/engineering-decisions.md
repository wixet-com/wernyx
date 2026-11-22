# Arquitectura de esta aplicación

## Guías compartidas

Las convenciones reutilizables y la interfaz pública del core tienen su documentación canónica dentro de `wx-api`:

- [Estructura y composición de aplicaciones](../../crates/wx-api/docs/application-structure.md).
- [Configuración y arranque](../../crates/wx-api/docs/configuration.md).
- [Autenticación](../../crates/wx-api/docs/authentication.md).
- [Paginación](../../crates/wx-api/docs/pagination.md).

Las guías se empaquetan con la biblioteca y aparecen en `wx_api::guides` al generar rustdoc. No mantener copias completas aquí. Este documento concreta cómo se aplican al backend del workspace.

## Paquetes y composición

- `crates/wx-api/`: core reutilizable, sin dependencia de los módulos ni del SQL de esta aplicación. Las features del binario reenvían las de la biblioteca.
- `crates/database/`: crate generado por Cornucopia; no editar manualmente.
- `src/bootstrap/mod.rs`: `build_app(Resources)` crea los repositorios concretos de usuarios/productos, aporta el resolver de usuarios locales y combina routers/OpenAPI.
- `src/main.rs`: llama a `wx_api::run(bootstrap::build_app)`.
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
- Los CRUD públicos de usuarios son ejemplos, no una política de gestión de cuentas lista para producción. El resolver puede aprovisionar perfiles verificados sin vincular por email; consultar la nota local de autenticación.

## Comprobaciones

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
