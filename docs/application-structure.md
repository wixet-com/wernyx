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
    api.rs                        # Solo si otros módulos lo usan
```

Un **módulo de proceso** (ver «Entre módulos») no tiene tablas: omite `domain/repository.rs` e `infrastructure/`, y sus `UseCases` reciben las interfaces públicas de los módulos que coordina en lugar de un repositorio.

Los archivos `mod.rs` organizan módulos y exports; no introducen delegaciones. No crear operaciones o piezas vacías sin necesidad. Si un archivo crece, dividirlo dentro de su capa por responsabilidades.

## Responsabilidades y dependencias

- `features/`: DTO y handlers HTTP por operación. Deserializar, normalizar y validar entrada; cargar identidad cuando corresponda; llamar al caso de uso y traducir resultados. Usar `ValidatedJson`/`ValidatedQuery` y `ApiError` en esta frontera.
- `application/`: métodos de `UseCases` que implementan directamente las operaciones y llaman al contrato del repositorio. No volver a funciones `execute` junto a los handlers. Reciben entrada normalizada/validada e identidad confiable; aplican autorización, negocio y coordinación. No usan Axum, `CurrentUser` ni errores/códigos HTTP.
- `domain/`: modelos y contratos de repositorio/listado, sin PostgreSQL ni tipos generados. Los modelos pueden compartir salida con `Serialize` y `ToSchema` cuando el contrato público coincide; revisar campos nuevos como cambios de API. Separar respuestas cuando representación, seguridad o evolución lo exijan. Mantener DTO de entrada separados.
- `infrastructure/`: adaptadores concretos de persistencia y mapeo de resultados, con consultas parametrizadas. Aplicar relaciones/propietario en SQL y garantizar integridad y atomicidad; no cargar datos ajenos para filtrarlos en memoria.
- `router.rs`: rutas y declaración OpenAPI del recurso. Bootstrap combina módulos y selecciona las implementaciones concretas; no contiene reglas de negocio.
- `api.rs` (opcional): la interfaz pública del módulo para otros módulos. Ver «Entre módulos».
- `mcp.rs` (opcional, feature `mcp`): compone las tools MCP del recurso, como `router.rs` compone los handlers. Cada tool vive en `features/` junto a su entrada, recibe el usuario autenticado y llama a un método de `UseCases`; ver [`guides::mcp`](crate::guides::mcp). `domain/`, `application/` e `infrastructure/` no conocen MCP.

Un caso de uso válido no supone una operación autorizada. Si mañana lo invoca un CLI, ese adaptador debe proporcionar el mismo contrato de entrada e identidad. Las comprobaciones dependientes del estado deben usar SQL restringido o transacciones para evitar carreras.

Una operación que deba ser atómica es un único método del repositorio: primero una sola sentencia SQL; si no cabe, `database::transaction` dentro del adaptador. La atomicidad termina en el límite del módulo: entre módulos no hay transacciones (ver «Entre módulos»). Si el caso de uso necesitara decidir entre escrituras, acordar el diseño antes de implementarlo. Ver [`guides::transactions`](crate::guides::transactions).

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

Cada módulo es una caja: posee sus tablas y sus reglas, y los demás solo lo usan a través de la interfaz que publica. Así un módulo cambia su esquema, sus consultas o sus casos de uso sin romper a nadie, y las reglas de un recurso se aplican siempre en el mismo sitio.

- **Tablas propias.** Cada tabla pertenece a un módulo, y solo el SQL de ese módulo la lee o la escribe. Las FK entre tablas de módulos distintos están permitidas: son integridad, y la base de datos las comprueba sin que un módulo lea las tablas de otro.
- **Interfaz pública.** Un módulo que otros necesitan publica `<módulo>/api.rs`: un trait con las operaciones que ofrece, implementado por sus propios `UseCases`, y los tipos que aparecen en él (reexportados de su `domain/`). Es lo único que otros módulos importan de él. Sus métodos son casos de uso, así que aplican las mismas reglas y la misma autorización que los handlers, y devuelven `ApplicationError`.
- **Vistas públicas** (opcional). Si una lectura necesita de verdad un `JOIN` con datos de otro módulo, ese módulo publica una vista en el esquema con las columnas que ofrece. La vista es parte de su interfaz: la mantiene él y se cambia con el mismo cuidado que el trait.
- **Sin ciclos.** El grafo de dependencias entre módulos es acíclico. Si dos módulos se necesitan mutuamente, la operación que los une pertenece a un tercero.
- **Procesos en su propio módulo.** Una operación que coordina varios módulos (dar de baja una cuenta, cerrar un pedido) vive en un módulo de proceso: sin tablas, con `UseCases` que reciben las interfaces públicas que usa. Ningún módulo de entidad coordina a otros.

| Caso | Solución |
|---|---|
| Usar un tipo de otro módulo (el usuario autenticado) | Importarlo de `<otro>::api`. |
| Leer datos de otro módulo | Un método de su interfaz (`count_owned`, `get`). Si hace falta un `JOIN`, una vista pública del otro módulo. |
| Escribir en varios módulos | Un módulo de proceso que llama a la interfaz de cada uno, paso a paso. |
| Reaccionar a un hecho de otro módulo | Llamarlo desde el proceso que lo provoca. Si hace falta desacoplarlo en el tiempo, eventos con outbox: se acuerda antes. |
| Componer | Bootstrap construye las implementaciones y se las pasa a quien las usa: `router(...)`, `mcp::tools(...)`. |

```rust,ignore
// products/api.rs: lo único que otros módulos ven de products
pub use super::domain::model::Product;

pub trait Products: Clone + Send + Sync + 'static {
    /// Número de productos del propietario.
    fn count_owned(&self, owner_id: Uuid) -> impl Future<Output = Result<i64, ApplicationError>> + Send;
    /// Borra todos los productos del propietario. Idempotente.
    fn delete_all_owned(&self, owner_id: Uuid) -> impl Future<Output = Result<u64, ApplicationError>> + Send;
}

impl<R: ProductRepository> Products for UseCases<R> { /* llama a sus métodos */ }

// account/application/use_cases.rs: un proceso, sin tablas
pub struct UseCases<U, P> { users: U, products: P }

impl<U: Users, P: Products> UseCases<U, P> {
    pub async fn delete_account(&self, user_id: Uuid) -> Result<(), ApplicationError> {
        self.products.delete_all_owned(user_id).await?;
        self.users.delete_user(user_id).await
    }
}
```

### Consistencia entre módulos

Entre módulos no hay transacciones: cada paso es atómico dentro de su módulo, pero el conjunto no. Diseñar el proceso para que eso sea seguro:

- **Pasos idempotentes y en orden seguro.** Si el proceso falla a medias, repetirlo debe terminarlo. En la baja de una cuenta, borrar primero los productos y después el usuario: si falla entre los dos, el usuario sigue existiendo y puede repetir la baja.
- **La base de datos sigue protegiendo la integridad.** Las FK `ON DELETE RESTRICT` impiden dejar huérfanos aunque otra petición se cuele entre dos pasos; el módulo dueño de la fila lo traduce a un `Conflict` (ver «Fila referenciada desde otro módulo» en [`guides::errors`](crate::guides::errors)) y el cliente puede repetir.
- **Si el estado intermedio no es aceptable,** el diseño de módulos es el que está mal: o los datos pertenecen al mismo módulo, o el proceso necesita compensaciones o eventos. Se acuerda antes de implementarlo.

### Lo que no se hace

- Importar de otro módulo algo que no esté en su `api.rs`: sus `UseCases`, su repositorio, sus modelos de dominio, sus features o su router.
- Leer o escribir las tablas de otro módulo desde el SQL propio, aunque sea «solo un `COUNT`».
- Abrir una transacción que abarque varios módulos o pasar un repositorio de un módulo a otro.
- Llamar a la interfaz de un módulo desde otro módulo de entidad para coordinar una escritura: eso es un proceso.

## Procedimiento y pruebas

1. Aplicar esta distribución; definir primero contratos, reglas de acceso y límites de la operación.
2. Implementar modelos/repositorio en dominio, caso de uso en aplicación y adaptador en infraestructura.
3. Añadir DTO/handler, rutas y OpenAPI y conectar los módulos desde el factory. Reutilizar el core sin añadirle imports de entidades o SQL propios.
4. Probar casos de uso directamente con repositorios falsos; HTTP para extractores, validación y respuestas; persistencia contra una base aislada. No construir `Valid(...)` manualmente como sustituto del extractor HTTP.
5. Probar acceso ajeno, relaciones incorrectas, entradas inválidas y concurrencia cuando corresponda; en listados, filtros, empates y cursores de otro ámbito.
6. Ejecutar formato, compilación, tests y Clippy aplicables. Mantener esquema/consultas y código generado coordinados, sin editar manualmente este último.

Estas convenciones reducen decisiones estructurales repetitivas, pero no definen las reglas de negocio. Si una necesidad no encaja, acordar la excepción antes de introducir otra distribución. La elección concreta de almacenamiento, entidades e identificadores pertenece a cada aplicación.
