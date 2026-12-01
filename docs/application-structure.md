# Estructura e integración de aplicaciones

La biblioteca comparte mecanismos, no entidades ni un CRUD universal. La aplicación conserva sus módulos, casos de uso, contratos, SQL, esquema de base de datos, autorización y resolver de usuarios locales. El core prepara recursos, conecta la infraestructura común y ejecuta HTTP/Lambda.

## Composición

```text
main → wx_api::run(Components::new().database().cursors().auth(), build_app)
         ├─ runtime y configuración de los componentes declarados
         ├─ build_app(Resources<Database, Cursors, Auth>): repositorios, resolver y routers propios
         └─ comprobación de base (si se declaró) y ejecución del runtime
```

El `main` declara los componentes que usa el servicio y el factory recibe exactamente esos en `Resources<D, C, A>`; pedir uno no declarado no compila (ver [`guides::components`](crate::guides::components)). El factory obtiene `resources.pool()` y `resources.cursor_signer()`, y construye el servicio de autenticación con `resources.auth_service(resolver).await?`. Pasa ese servicio a la función `router` de cada módulo con rutas protegidas, que lo guarda en su estado junto a los casos de uso (`impl FromRef`). Combina sus routers y OpenAPI y devuelve `Application::new(router, openapi)`.

El factory se ejecuta una vez al inicio: no hay un registro dinámico de servicios ni callbacks nuevos por petición. `Application::into_router` permite probar el resultado sin listener. El ejemplo compilable `examples/minimal.rs` muestra las interfaces públicas sin depender de otra aplicación. Su resolver devuelve `None` deliberadamente; sustituirlo por resolución real antes de esperar acceso a `/me`.

## Dependencias de la API pública

La API pública de `wx_api` usa tipos de otros crates. Una aplicación que compile con otra versión de cualquiera de ellos tiene dos crates distintos con el mismo nombre, y el error se ve así: *expected `axum::Router`, found `axum::Router`*. Por eso `wx_api` los reexporta:

| Reexportación | Dónde aparece | Dependencia directa en la aplicación |
|---|---|---|
| `wx_api::axum` (y `wx_api::axum::http`) | `Application::new`, extractores, `bearer_token` | No: usar la reexportación |
| `wx_api::opentelemetry` | métricas | No: usar la reexportación |
| `wx_api::utoipa` | `Application::new`, `ApiErrorResponse` | Sí, para `#[derive(OpenApi, ToSchema)]` y `#[utoipa::path]` |
| `wx_api::validator` | `ValidatedJson`, `ValidatedQuery` | Sí, para `#[derive(Validate)]` |
| `wx_api::uuid` | `AuthenticatedUser::id` | Opcional: los modelos de dominio suelen importarlo directamente |
| `wx_api::deadpool_postgres`, `wx_api::tokio_postgres` | `Resources::pool`, `database::transaction`, `violated_constraint` | Opcional: el código generado por Cornucopia depende de ellos directamente |
| `wx_api::tracing_subscriber` | `Components::tracing_layer` | No para filtros y capas propias; los crates de capas externas (Sentry, OpenTelemetry) deben depender de la misma versión 0.3 |
| `wx_api::anyhow` | `ApplicationError::Internal`, `UserResolver::resolve`, cuerpo de `database::transaction`, `build_app` | Opcional: la aplicación suele declararlo para sus propias funciones, con la misma versión 1.x |

Reglas:

- **Sin derives, usar la reexportación.** Por ejemplo, `use wx_api::axum::{Router, routing::get};`. Así no hay una segunda versión que mantener.
- **Con derives, dependencia directa con la misma versión.** Los derives generan rutas absolutas (`::utoipa::…`, `::validator::…`) y necesitan el crate como dependencia directa, con la versión que declara el `Cargo.toml` de `wx-api`. Lo mismo vale para activar una feature de Axum, como `macros` para `debug_handler`: se declara `axum` con la misma versión solo para eso y se sigue importando desde `wx_api::axum`.
- **Una sola versión de cada crate reexportado en `Cargo.lock`.** `cargo tree -d` muestra duplicados; si aparece uno, alinear la dependencia directa con la de `wx-api`.
- **Una versión mayor nueva rompe `wx-api`.** Subir la versión mayor (o la menor en `0.x`) de un crate reexportado es un cambio incompatible de `wx-api`.
- **Lo que no se reexporta.** `serde` y `tokio` son estables en 1.x y no se reexportan. `thiserror` solo se usa dentro de `wx_api`: sus errores ([`Error`](crate::Error), [`ConfigError`](crate::ConfigError), [`TransactionError`](crate::database::TransactionError)) son tipos propios. Ver [`guides::errors`](crate::guides::errors).

## Estructura estándar de un módulo

La siguiente convención es reutilizable para aplicaciones que adopten esta base; la biblioteca no crea ni descubre estos directorios automáticamente.

```text
src/
  main.rs
  bootstrap/mod.rs
  modules/<recurso>/
    mod.rs
    domain/
      mod.rs
      model.rs
      repository.rs
      repository/pagination.rs    # Solo con listados paginados
    application/
      mod.rs
      use_cases.rs
    infrastructure/
      mod.rs
      postgres_repository.rs
    features/
      mod.rs
      <operacion>.rs
    router.rs
    mcp.rs                        # Solo con tools MCP
```

Los archivos `mod.rs` organizan módulos y exports; no introducen delegaciones. No crear operaciones o piezas vacías sin necesidad. Si un archivo crece, dividirlo dentro de su capa por responsabilidades.

## Responsabilidades y dependencias

- `features/`: DTO y handlers HTTP por operación. Deserializar, normalizar y validar entrada; cargar identidad cuando corresponda; llamar al caso de uso y traducir resultados. Usar `ValidatedJson`/`ValidatedQuery` y `ApiError` en esta frontera.
- `application/`: métodos de `UseCases` que implementan directamente las operaciones y llaman al contrato del repositorio. No volver a funciones `execute` junto a los handlers. Reciben entrada normalizada/validada e identidad confiable; aplican autorización, negocio y coordinación. No usan Axum, `CurrentUser` ni errores/códigos HTTP.
- `domain/`: modelos y contratos de repositorio/listado, sin PostgreSQL ni tipos generados. Los modelos pueden compartir salida con `Serialize` y `ToSchema` cuando el contrato público coincide; revisar campos nuevos como cambios de API. Separar respuestas cuando representación, seguridad o evolución lo exijan. Mantener DTO de entrada separados.
- `infrastructure/`: adaptadores concretos de persistencia y mapeo de resultados, con consultas parametrizadas. Aplicar relaciones/propietario en SQL y garantizar integridad y atomicidad; no cargar datos ajenos para filtrarlos en memoria.
- `router.rs`: rutas y declaración OpenAPI del recurso. Bootstrap combina módulos y selecciona las implementaciones concretas; no contiene reglas de negocio.
- `mcp.rs` (opcional, feature `mcp`): compone las tools MCP del recurso, como `router.rs` compone los handlers. Cada tool vive en `features/` junto a su entrada, recibe el usuario autenticado y llama a un método de `UseCases`; ver [`guides::mcp`](crate::guides::mcp). `domain/`, `application/` e `infrastructure/` no conocen MCP.

Un caso de uso válido no supone una operación autorizada. Si mañana lo invoca un CLI, ese adaptador debe proporcionar el mismo contrato de entrada e identidad. Las comprobaciones dependientes del estado deben usar SQL restringido o transacciones para evitar carreras.

Una operación que deba ser atómica es un único método del repositorio: primero una sola sentencia SQL; si no cabe, `database::transaction` dentro del adaptador. Si el caso de uso necesitara decidir entre escrituras, acordar el diseño antes de implementarlo. Ver [`guides::transactions`](crate::guides::transactions).

## Recursos anidados

- Usar nombres plurales y parámetros inequívocos. Anidar colecciones cuando el padre define su ámbito; para elementos con UUID global, preferir rutas directas sin repetir todos sus antecesores.
- Por defecto, como máximo un padre; documentar una necesidad contractual antes de añadir jerarquías profundas o aliases redundantes.
- La funcionalidad y el registro de rutas pertenecen al módulo del recurso sobre el que operan, no al primer nombre de la URL. `Router::nest` solo agrupa prefijos: no comprueba existencia, relaciones ni permisos.
- El caso de uso autoriza el padre; en recursos privados, un padre inexistente o ajeno devuelve un resultado que HTTP traduce a `404`. Un padre autorizado sin hijos devuelve una página vacía. Aplicar igualmente ese ámbito en SQL.
- En creación anidada, usar la relación del path autorizado, no un ID alternativo del body. Si una ruta contiene padre e hijo, comprobar la relación de ambos.
- La ruta directa de un hijo debe comprobar el acceso mediante sus relaciones. No confundir un UUID válido con permiso de acceso.
- Los aliases reutilizan casos de uso y motor de paginación, nunca delegaciones entre handlers. Vincular padre/contexto efectivo a los cursores.
- Declarar la ruta completa y su seguridad en OpenAPI y en la configuración del gateway. El nesting no hereda una política de acceso del padre.

## Entre módulos

Un módulo solo usa de otro sus modelos de dominio (`<otro>::domain::model`, como el usuario autenticado). Nunca usa sus `UseCases`, su repositorio, sus features ni su router. Así cada módulo cambia sin romper a los demás, y dos tipos `UseCases` nunca coinciden en el mismo archivo.

| Caso | Solución |
|---|---|
| Escribir en tablas de varios módulos | La operación pertenece al módulo del recurso principal, y su SQL escribe todas las tablas implicadas. Ver [`guides::transactions`](crate::guides::transactions). |
| Leer datos de otro módulo | El puerto del propio módulo pide lo que necesita, con su propio lenguaje (una proyección en `domain/`), y su SQL lee las tablas ajenas. |
| Depender de una regla que decide otro módulo | Un trait pequeño en el `domain/` del módulo que la necesita, con un adaptador conectado en bootstrap. Es raro: se acuerda antes. |
| Componer | Cada módulo expone `router(...)` y, con MCP, `mcp::tools(...)`. Bootstrap los une sin nombrar sus `UseCases`. |

Ejemplo de lectura: un resumen de la cuenta que incluye cuántos productos tiene el usuario pertenece a `users`. Su puerto declara `product_count(user_id)` y su SQL cuenta en la tabla de productos:

```rust,ignore
// users/domain/repository.rs
fn product_count(&self, user_id: Uuid) -> impl Future<Output = anyhow::Result<i64>> + Send;

// users/application/use_cases.rs
pub async fn account_summary(&self, user: AppUser) -> Result<AccountSummary, ApplicationError> {
    let product_count = self.repository.product_count(user.id).await?;
    Ok(AccountSummary { user, product_count })
}
```

Lo que **no** se hace es construir `products::application::UseCases` (o el repositorio de productos) dentro de `users` y contar su listado. Eso acopla los dos módulos: `users` pasaría a depender de los filtros, la paginación y la autorización de `products`, y bootstrap tendría que pasarle otro repositorio.

## Procedimiento y pruebas

1. Aplicar esta distribución; definir primero contratos, reglas de acceso y límites de la operación.
2. Implementar modelos/repositorio en dominio, caso de uso en aplicación y adaptador en infraestructura.
3. Añadir DTO/handler, rutas y OpenAPI y conectar los módulos desde el factory. Reutilizar el core sin añadirle imports de entidades o SQL propios.
4. Probar casos de uso directamente con repositorios falsos; HTTP para extractores, validación y respuestas; persistencia contra una base aislada. No construir `Valid(...)` manualmente como sustituto del extractor HTTP.
5. Probar acceso ajeno, relaciones incorrectas, entradas inválidas y concurrencia cuando corresponda; en listados, filtros, empates y cursores de otro ámbito.
6. Ejecutar formato, compilación, tests y Clippy aplicables. Mantener esquema/consultas y código generado coordinados, sin editar manualmente este último.

Estas convenciones reducen decisiones estructurales repetitivas, pero no definen las reglas de negocio. Si una necesidad no encaja, acordar la excepción antes de introducir otra distribución. La elección concreta de almacenamiento, entidades e identificadores pertenece a cada aplicación.
