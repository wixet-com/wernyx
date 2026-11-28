# API Axum

API Rust organizada por módulos y funcionalidades, con PostgreSQL 18, consultas generadas con Cornucopia, OpenAPI y paginación por cursor firmado.

## Políticas de organización y rutas

Los [contratos de arquitectura y persistencia](docs/ai/engineering-decisions.md) especifican el flujo handler → caso de uso → repositorio, cómo compartir modelos del módulo con las respuestas y cómo implementar consultas SQL tipadas por operación. Los handlers adaptan HTTP y los casos de uso aplican las operaciones y autorización sin depender de Axum ni de `ApiError`.

Los recursos persistidos siguen una estructura estándar: `domain/`, `application/`, `infrastructure/`, `features/` y `router.rs`. El documento incluye la plantilla y el procedimiento para añadir funcionalidades siguiendo usuarios y productos, sin redefinir la organización en cada módulo.

### Core reutilizable y composición propia

El core es el crate **`wx-api`** (Wixet API), ubicado en [`crates/wx-api/`](crates/wx-api/README.md) e importado en Rust como `wx_api`. La aplicación lo usa como dependencia local y conserva `src/modules/` y `bootstrap::build_app` para su funcionalidad y composición. El core no conoce usuarios, productos ni sus consultas.

```rust
#[tokio::main]
async fn main() -> Result<(), wx_api::Error> {
    wx_api::run(Components::new().database().cursors().auth(), bootstrap::build_app).await
}
```

El `main` declara los componentes que usa (base de datos, cursores, autenticación) y `build_app` los recibe ya validados en `Resources`; pedir uno no declarado no compila. `build_app` conecta repositorios, resolver local y routers/OpenAPI. El core instala la infraestructura común y ejecuta HTTP o Lambda. La composición se realiza una vez al arrancar, sin un sistema de plugins por petición. El workspace contiene la aplicación, `wx-api` y el crate `database` generado por Cornucopia; no se ha publicado ninguna biblioteca. Las features de arranque de la aplicación reenvían las del mismo nombre a `wx-api`.

Las guías genéricas se mantienen únicamente en el crate y viajan con él: [configuración](crates/wx-api/docs/configuration.md), [autenticación](crates/wx-api/docs/authentication.md), [paginación](crates/wx-api/docs/pagination.md), [transacciones](crates/wx-api/docs/transactions.md), [métricas](crates/wx-api/docs/metrics.md) y [estructura](crates/wx-api/docs/application-structure.md). Este README y `docs/ai/` describen el backend de ejemplo y cómo aplicar aquí esos contratos. También pueden consultarse desde rustdoc con `cargo doc -p wx-api --all-features --no-deps --open`.

La [política de recursos anidados](docs/ai/nested-resources.md) define cuándo anidar URLs y dónde incluir su código:

- Colecciones bajo su padre cuando este define el ámbito; elementos con UUID global, preferentemente en rutas directas.
- Handlers, DTO y registro de rutas en el módulo del recurso hijo, no en el del padre de la URL. Bootstrap solo combina routers.
- El nesting no concede permisos: se comprueban relaciones y propietario en SQL y se documenta la seguridad de cada operación.

El ejemplo existente `/users/{id}/products` pertenece a `products` y mantiene su restricción al usuario autenticado. Los ejemplos de ubicaciones de la política son propuestas, no endpoints disponibles.

La [evaluación de modelos nuevos](docs/ai/model-evaluation.md) contiene el encargo de prueba, los criterios de revisión y una ficha para registrar resultados.

## Modos de ejecución

| Modo | Feature de compilación | `AUTH_PROVIDER` | Dónde se verifica el JWT |
|---|---|---|---|
| HTTP local + Better Auth | `auth-better-auth-jwt` | `better-auth-jwt` | En esta API, mediante JWKS |
| HTTP o Lambda + Amazon Cognito | `auth-cognito` | `cognito` | En esta API, mediante el JWKS del user pool |
| HTTP o Lambda + otro emisor OIDC | `auth-jwt` | `jwt` | En esta API, mediante JWKS (EdDSA, RS256 o ES256) |
| AWS HTTP API Gateway → Lambda | `auth-aws-gateway` | `aws-gateway` | En el authorizer JWT de API Gateway |

**Se necesitan ambas cosas:** la feature incorpora el provider al binario y `AUTH_PROVIDER` selecciona su configuración al arrancar. El runtime no depende de las features: se usa Lambda cuando existe `AWS_LAMBDA_RUNTIME_API` y servidor HTTP en otro caso. No hay provider por defecto; `cargo run` sin una feature de autenticación no basta para arrancar la aplicación.

## Requisitos y preparación común

- Rust/Cargo recientes, compatibles con la edición 2024 y las dependencias del proyecto.
- PostgreSQL **18 o superior**: las claves primarias usan `uuidv7()`.
- OpenSSL para generar la clave de firma de cursores.
- [pg-schema-diff](https://github.com/stripe/pg-schema-diff) para aplicar el esquema y [Cornucopia](https://github.com/cornucopia-rs/cornucopia) para regenerar las consultas.
- Un servicio Better Auth independiente, configurado con el plugin JWT/JWKS. Este repositorio no arranca ni instala ese servicio.

### Base de datos

Configurar la conexión de **esta API**:

```sh
export DATABASE_URL='postgres://postgres:tu_password@localhost:5432/tu_base'
```

Para Neon u otro servidor remoto que requiera cifrado, incluir `sslmode=require` explícitamente:

```sh
export DATABASE_URL='postgres://usuario:clave@servidor.example/base?sslmode=require'
```

Sin ese parámetro no hay TLS. La política completa y los modos admitidos se definen en la [configuración PostgreSQL del core](crates/wx-api/docs/configuration.md#postgresql-y-tls).

El esquema es declarativo y **no hay migraciones**: `sql/schema/schema.sql` describe el estado deseado y pg-schema-diff lleva la base hasta él, tanto si está vacía como si ya tiene una versión anterior:

```sh
pg-schema-diff plan --from-dsn "$DATABASE_URL" --to-dir sql/schema    # revisar
pg-schema-diff apply --from-dsn "$DATABASE_URL" --to-dir sql/schema --allow-hazards INDEX_BUILD
```

Autorizar solo los hazards revisados; `DELETES_DATA` nunca sin revisión humana. Los cambios que transforman datos existentes (renombrados, columnas `NOT NULL` en tablas con filas) se hacen en fases. El flujo completo, la política de hazards y sus límites están en [Esquema de base de datos](docs/ai/database-schema.md).

### Clave HMAC de los cursores

Generar una clave una sola vez:

```sh
openssl rand -base64 32
```

Guardar el resultado de forma segura y usarlo como variable de entorno:

```sh
export CURSOR_HMAC_KEY='<resultado del comando anterior>'
```

Debe representar exactamente 32 bytes en Base64 estándar. Conservarla entre reinicios y compartirla entre réplicas; cambiarla invalida los cursores anteriores. No subirla a Git. No es un token de autenticación ni el secreto de Better Auth: los cursores los genera automáticamente la API en `next_cursor`.

### De dónde sale la configuración

`src/main.rs` declara los componentes (`Components::new().database().cursors().auth()`) y `wx_api::run` lee sus variables de entorno antes de llamar a `bootstrap::build_app`, que recibe el pool, el firmante de cursores y el servicio de autenticación ya construidos. Ni el `main` ni el bootstrap leen variables.

| Declaración | Variables |
|---|---|
| `.database()` | `DATABASE_URL`; opcionales `DATABASE_POOL_MAX_SIZE` (20 por defecto, 2 en Lambda) y `DATABASE_POOL_TIMEOUT_SECONDS` (5) |
| `.cursors()` | `CURSOR_HMAC_KEY` |
| `.auth()` | `AUTH_PROVIDER` y las del provider elegido |
| Siempre | `LOG_FORMAT`, `RUST_LOG`, `WX_RUNTIME`, `PORT`, `REQUEST_TIMEOUT_SECONDS`, `CORS_ALLOWED_ORIGINS`, `OTEL_*` |

Esta aplicación usa solo variables de entorno. Si algún valor tuviera que obtenerse al arrancar desde otro sitio (AWS Secrets Manager, SSM, Vault), se cambia la declaración del `main` por su variante `_with`, sin tocar `build_app`:

```rust
use wx_api::{database::DatabaseConfig, pagination::CursorSigner};

// Función propia de la aplicación; sus errores se envuelven como `wx_api::Error::Application`.
let secrets = read_secrets().await.map_err(wx_api::Error::Application)?;
let components = Components::new()
    .database_with(DatabaseConfig::new(secrets.database_url).max_connections(5))
    .cursors_with(CursorSigner::from_base64(&secrets.cursor_key)?)
    .auth();
wx_api::run(components, bootstrap::build_app).await
```

Con `_with` no se leen las variables de ese componente, y los valores no indicados toman los predeterminados de la biblioteca, no los del entorno. No usar `std::env::set_var`: es `unsafe` en Rust 2024 y `tests/architecture.rs` lo rechaza. Para configurar la autenticación desde código, no se declara `.auth()` y se construye el provider en `build_app`. Ver «Configuración desde código» en la [guía de componentes](crates/wx-api/docs/components.md) y todas las variables en la de [configuración](crates/wx-api/docs/configuration.md).

## 1. Arrancar en local con Better Auth

### Preparar Better Auth

El servicio Better Auth debe estar ejecutándose, por ejemplo en `http://localhost:3001`, y publicar su JWKS, normalmente en `/api/auth/jwks`.

Configurar su plugin JWT con:

- Algoritmo **EdDSA con Ed25519**, predeterminado de Better Auth. El preset `better-auth-jwt` solo admite ese algoritmo; no requiere configuración para elegirlo.
- Un issuer y una audience explícitos, que coincidan exactamente con los valores configurados en la API.
- `sub` igual al identificador estable del usuario de Better Auth.
- Claims `name` y `email` para crear automáticamente el usuario local en su primer acceso. El nombre completo se guarda en `first_name`, dejando `last_name` vacío.

Los valores siguientes son un ejemplo: si tu Better Auth emite otros `iss` o `aud`, debes usar esos valores y configurar el servicio de forma coherente. No son necesariamente la URL de esta API.

### Variables y comando de arranque

En la misma terminal donde se definieron `DATABASE_URL` y `CURSOR_HMAC_KEY`:

```sh
export AUTH_PROVIDER='better-auth-jwt'
export AUTH_ISSUER='http://localhost:3001'
export AUTH_AUDIENCE='http://localhost:3001'
export AUTH_JWKS_URL='http://localhost:3001/api/auth/jwks'

# Opcionales:
export PORT=3000
export AUTH_JWKS_CACHE_SECONDS=300
export AUTH_HTTP_TIMEOUT_SECONDS=5
# Frontend en otro origen (sin definir, no hay cabeceras CORS):
export CORS_ALLOWED_ORIGINS='http://localhost:5173'

cargo run --no-default-features --features auth-better-auth-jwt
```

La API escucha en `http://localhost:3000`. Para usar otro puerto:

```sh
PORT=4000 cargo run --no-default-features --features auth-better-auth-jwt
```

No se carga `.env` automáticamente: las variables deben estar exportadas o ser inyectadas por tu herramienta. Las variables, límites y comportamiento de caché están en las guías de [configuración](crates/wx-api/docs/configuration.md) y [autenticación](crates/wx-api/docs/authentication.md) del core. El ejemplo anterior prepara el modo local de esta aplicación, no reemplaza esos contratos.

### Comprobar la API

```sh
curl http://localhost:3000/health/ready
curl http://localhost:3000/openapi.json
curl 'http://localhost:3000/users?limit=20&sort=id&direction=desc'
curl 'http://localhost:3000/users?first_name=ana&sort=last_name&direction=asc'
```

Los filtros `first_name` y `last_name` buscan contenido literal sin distinguir mayúsculas, con al menos 3 caracteres (`422` si son más cortos). Usan la [búsqueda híbrida](crates/wx-api/docs/pagination.md#búsqueda-por-texto) con `pg_trgm`, de coste acotado tanto para términos frecuentes como raros.

Los logs son JSON por defecto; en local suele ser más cómodo `LOG_FORMAT=text`. Cada respuesta incluye `x-request-id` para localizar su traza.

`/openapi.json` devuelve la especificación JSON; no se incluye una interfaz Swagger UI.

### Métricas con OpenTelemetry

Compilar con `otel` y apuntar a un collector OTLP/HTTP:

```sh
export OTEL_SERVICE_NAME='prueba-axum'
export OTEL_EXPORTER_OTLP_ENDPOINT='http://localhost:4318'
cargo run --no-default-features --features auth-better-auth-jwt,otel
```

Se exportan la duración por ruta y, fuera de Lambda, las peticiones en curso y el estado del pool de PostgreSQL. Como métrica de negocio, `users.provisioned` cuenta las cuentas creadas en el primer acceso (`src/modules/users/infrastructure/metrics.rs`): ocurre dentro de cualquier petición autenticada y las métricas HTTP no lo distinguen. Variables, métricas y reglas para añadir las de negocio: [guía de métricas](crates/wx-api/docs/metrics.md).

El exportador se elige con `OTEL_METRICS_EXPORTER`, sin cambiar código: `otlp` (por defecto) para cualquier backend OTLP, o `emf` para CloudWatch, que escribe las métricas en stdout en *Embedded Metric Format* y CloudWatch Logs las extrae. Comparativa y estimación de costes: [exportación de métricas](crates/wx-api/docs/metrics-export.md#elegir-exportador).

En Lambda (`--features auth-aws-gateway,otel`) las métricas se exportan al terminar cada invocación, después de entregar la respuesta. Si el destino es CloudWatch, lo más simple es `OTEL_METRICS_EXPORTER=emf`, sin capa ni red. Para otros backends, una capa de collector en la función (`OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318`) y `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=delta` si el backend lo admite: ver [Lambda en la guía de exportación](crates/wx-api/docs/metrics-export.md#en-lambda).

Para probarlo en local con [Cargo Lambda](https://www.cargo-lambda.info/) y un collector OTLP en `localhost:4318` (por ejemplo `docker run -p 4318:4318 otel/opentelemetry-collector` con un exportador `debug`):

```sh
cargo lambda watch --features auth-aws-gateway,otel -p 9010 \
  --env-var DATABASE_URL=postgres://... \
  --env-var CURSOR_HMAC_KEY=... \
  --env-var AUTH_PROVIDER=aws-gateway \
  --env-var AUTH_AWS_API_ID=... --env-var AUTH_AWS_ACCOUNT_ID=... --env-var AUTH_ISSUER=... \
  --env-var OTEL_SERVICE_NAME=prueba-axum \
  --env-var OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:4318
curl 'http://127.0.0.1:9010/lambda-url/prueba_axum/users?limit=1'
```

Cada petición produce un envío al collector justo después de responder. `--env-file` de Cargo Lambda 1.3 no acepta todos los valores; usar `--env-var`.

Para EMF, sustituir la última `--env-var` por `--env-var OTEL_METRICS_EXPORTER=emf`, sin collector: tras cada respuesta aparecen en la salida de `cargo lambda watch` las líneas JSON con `"_aws"` que CloudWatch convertiría en métricas.

Para `/me`, obtener primero un JWT del **plugin JWT de Better Auth** mediante su cliente (`authClient.token()`) o su endpoint `/api/auth/token`, usando una sesión válida en Better Auth. No confundirlo con la cookie de sesión o su caché JWT.

```sh
export ACCESS_TOKEN='<JWT obtenido de Better Auth>'
curl -H "Authorization: Bearer $ACCESS_TOKEN" http://localhost:3000/me
```

`/me` devuelve el usuario local y, si no existe, lo crea con los claims válidos `name` y `email`. Sin perfil suficiente para el alta devuelve `403`; sin token, `401`.

## 2. Ejecutar con AWS HTTP API Gateway y Lambda

En este modo la aplicación **no abre un puerto HTTP**: al detectar `AWS_LAMBDA_RUNTIME_API`, que Lambda define siempre, atiende invocaciones (ver [runtime](crates/wx-api/docs/configuration.md#runtime)). API Gateway verifica la credencial y Lambda recibe el contexto del authorizer. El binario no incluye el verificador JWT local ni su cliente JWKS.

### Compilar y empaquetar

Compilar para el sistema y arquitectura de Lambda, no simplemente para el sistema de desarrollo. Por ejemplo, con [Cargo Lambda](https://www.cargo-lambda.info/) instalado, para una función ARM64:

```sh
cargo lambda build --release --arm64 --output-format zip \
  --no-default-features --features auth-aws-gateway
```

La función debe usar la arquitectura correspondiente y un runtime personalizado compatible, por ejemplo `provided.al2023`. El paquete debe contener el ejecutable `bootstrap`. Cargo Lambda empaqueta el binario; **este repositorio no crea automáticamente la función, API Gateway, permisos IAM ni conectividad de base de datos**.

Para comprobar únicamente la compilación en tu máquina, sin producir necesariamente un artefacto compatible con Lambda:

```sh
cargo build --release --no-default-features --features auth-aws-gateway
```

Ejecutar ese binario fuera de Lambda arrancaría el runtime HTTP, y `AUTH_PROVIDER=aws-gateway` lo rechaza porque el contexto del authorizer solo llega en Lambda. Para probarlo en local, usar `cargo lambda watch` como en la sección de métricas.

### Variables de entorno de la función

Configurar las variables del [modo AWS descrito por wx-api](crates/wx-api/docs/configuration.md#contexto-de-aws-gateway) **en Lambda**, no solo en la terminal de compilación. Seleccionar `AUTH_PROVIDER=aws-gateway` y usar la base, issuer, API ID, cuenta y clave HMAC de esta aplicación. Si la API Gateway ya configura CORS, no definir `CORS_ALLOWED_ORIGINS`.

### Configuración necesaria en AWS

Cumplir las [obligaciones de despliegue del provider AWS](crates/wx-api/docs/authentication.md#aws-http-api-v2-y-lambda): payload v2, authorizer compatible, restricciones IAM y conectividad. En este backend, asignar el authorizer a `GET /me`, `DELETE /me`, `GET /products`, `POST /products`, `DELETE /products/{id}` y `GET /users/{id}/products`. Las rutas públicas no lo exigen.

El JWT EdDSA predeterminado de Better Auth/Neon no es compatible con el authorizer JWT nativo; para mantenerlo, usar el verificador JWT dentro de Lambda (`runtime-lambda,auth-better-auth-jwt`). Con Cognito puede usarse su authorizer nativo (`aws-gateway`) o verificar en la API con `runtime-lambda,auth-cognito`; ver [variables de Cognito](crates/wx-api/docs/configuration.md#amazon-cognito). No se ha validado un despliegue AWS real de esta aplicación.

## Usuario local y rutas protegidas

`CurrentUser<AppUser>` busca en `users` el par **`auth_issuer` + `auth_subject`**, donde `auth_subject` es el ID de Better Auth enviado en `sub`. Devuelve el UUID y perfil de nuestra base, incluido el email local.

Si el vínculo no existe y la identidad verificada aporta `name` y `email` válidos, se crea automáticamente una fila: `first_name = name`, `last_name = ''` y un UUIDv7 generado por PostgreSQL. Los datos se normalizan y validan antes del alta; las peticiones concurrentes obtienen la misma cuenta. Esto funciona tanto con JWT local como con el contexto autenticado de API Gateway.

No se vincula por coincidencia de email ni se sobrescribe el perfil de una cuenta existente. Sin ambos claims no se crea una cuenta nueva (`403`), pero una cuenta ya vinculada sigue funcionando sin ellos. Las filas sin `auth_issuer`/`auth_subject` (por ejemplo, las creadas por el CRUD público) quedan sin vincular: no se reasignan automáticamente a una identidad por nombre o correo.

El alta no copia roles ni concede permisos de negocio. El correo del token no se considera verificado solo por estar firmado. Eliminar la fila local **no revoca** la identidad externa: puede volver a aprovisionarse mientras siga autenticada; los bloqueos definitivos son responsabilidad de la aplicación.

**Estado actual de las rutas:**

- `GET /me`: protegido; exige identidad válida y resuelve o crea el usuario local con su perfil.
- `DELETE /me`: protegido; baja atómica de la cuenta autenticada y de todos sus productos (`204`).
- `GET /products`, `POST /products`, `DELETE /products/{id}`, `GET /users/{id}/products`: protegidos y limitados a los productos del usuario autenticado.
- `GET /health` y `GET /health/ready`: públicos, sondas del orquestador.
- CRUD `/users` y `GET /openapi.json`: públicos. No desplegar los CRUD de demostración sin decidir antes su política de acceso. `DELETE /users/{id}` devuelve `409 user_has_products` si el usuario tiene productos: no los borra en cascada.
- La base no impone ACL ni roles; cada aplicación implementa sus permisos de negocio.

## Ejemplo: productos del usuario autenticado

El módulo `src/modules/products/` muestra una entidad con relación a usuarios: modelo, repositorio, contrato de paginación y slices de creación, listado y borrado. Reutiliza los extractores de autenticación, validación, errores, OpenAPI y cursores HMAC.

Cada producto tiene UUIDv7, `user_id`, `name` y `description`. El propietario se obtiene siempre de `CurrentUser`; **no se admite `user_id` ni `owner_id` en el body o la query**. El nombre y la descripción son obligatorios, se recortan sus espacios exteriores y admiten respectivamente 1–100 y 1–2000 caracteres sin controles.

Con `ACCESS_TOKEN` obtenido de Better Auth y la API ejecutándose en el puerto 3000:

```sh
# Crear: devuelve 201 y el producto con su ID y propietario.
curl -X POST http://localhost:3000/products \
  -H "Authorization: Bearer $ACCESS_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"name":"Teclado","description":"Teclado mecánico"}'

# Listar únicamente los propios. Orden: id o name; dirección: asc o desc.
curl -H "Authorization: Bearer $ACCESS_TOKEN" \
  'http://localhost:3000/products?limit=20&sort=name&direction=asc&name=teclado'

# Sustituir el ID por el devuelto al crear el producto.
curl -X DELETE 'http://localhost:3000/products/<id-del-producto>' \
  -H "Authorization: Bearer $ACCESS_TOKEN"
```

El listado devuelve `items`, `next_cursor` y `has_more`; se continúa con `after` conservando filtros y orden. El cursor está vinculado también al usuario local: no puede reutilizarse al cambiar de cuenta. El filtro `name` busca contenido literal sin distinguir mayúsculas; `%` y `_` no son comodines.

Un borrado propio devuelve `204`; un producto inexistente o ajeno devuelve el mismo `404`, sin revelar su existencia. Todas las consultas aplican el propietario en SQL, no filtrando resultados después. La relación con `users` usa `ON DELETE RESTRICT`: no se borran productos en cascada desde el CRUD público de usuarios, que responde `409 user_has_products`. La baja de la propia cuenta con sus productos es `DELETE /me`, que los borra junto al usuario en una sola sentencia atómica:

```sh
curl -X DELETE -H "Authorization: Bearer $ACCESS_TOKEN" http://localhost:3000/me
```

Borrar la cuenta local no revoca la identidad externa: un acceso posterior con perfil suficiente crea una cuenta nueva y vacía.

Las políticas públicas anteriores de `/users` no se han ampliado ni convertido en una ACL global.

### Ruta anidada: productos de un usuario

```sh
# USER_ID es el UUID local devuelto por GET /me, no el sub de Better Auth.
export USER_ID='<tu UUID local>'
curl -H "Authorization: Bearer $ACCESS_TOKEN" \
  "http://localhost:3000/users/$USER_ID/products?limit=20&sort=name&direction=asc"
```

El ejemplo se registra realmente con `Router::nest` en `src/modules/products/router.rs`:

```rust
.nest(
    "/users/{id}",
    Router::new().route("/products", get(features::list_user_products::handler::<R>)),
)
```

El handler `list_user_products.rs` invoca el método correspondiente de `products/application/use_cases.rs`, que comprueba que el padre de la ruta corresponde al usuario autenticado y reutiliza el caso de uso del listado propio. Los modelos están en `domain/model.rs`, el contrato de persistencia en `domain/repository.rs` y su implementación PostgreSQL en `infrastructure/postgres_repository.rs`. No hay delegación entre handlers ni lógica de paginación duplicada: ambas URLs admiten los mismos parámetros y pueden compartir cursores para la misma cuenta, filtros y orden.

La ruta anidada **no concede acceso a productos de otros usuarios**: un UUID de otro usuario o desconocido devuelve `404`; sin autenticación devuelve `401`. El propietario de la consulta continúa saliendo de `CurrentUser`, no del path. Listar productos ajenos requeriría una política de permisos adicional, que este ejemplo no incorpora. `GET /users/{id}` conserva su comportamiento anterior y no se han añadido POST/DELETE anidados.

## Problemas habituales

| Problema | Qué revisar |
|---|---|
| “El provider requiere compilar con…” | Usar la feature que corresponde a `AUTH_PROVIDER` |
| Error al arrancar por JWKS | Emisor accesible, URL correcta, claves OKP/Ed25519 aplicables y configuración obligatoria |
| `401` en `/me` local | JWT del plugin válido, firma, issuer, audience y expiración |
| `403` en `/me` | Identidad nueva sin los claims `name` y `email` necesarios para crear su perfil |
| `503` durante autenticación local | No se pudieron actualizar las claves necesarias; revisar JWKS y conectividad |
| `401` en Lambda | Contexto del authorizer, payload v2, API ID, cuenta e issuer |
| Puerto ocupado | Cambiar `PORT` o detener el otro proceso |
| `503` con `request_timeout` | El handler superó `REQUEST_TIMEOUT_SECONDS`; buscar su `x-request-id` en los logs |
| `/health/ready` devuelve `503` | PostgreSQL no responde en 2 s; el evento `WARN` indica la causa |

## Pruebas y documentación técnica

El `justfile` agrupa las comprobaciones (requiere [just](https://github.com/casey/just); `just` sin argumentos las lista):

```sh
just check          # formato, clippy con y sin features, pruebas
just features       # clippy en cada combinación de features (cargo-hack)
just test-postgres  # pruebas ignoradas contra un PostgreSQL 18 desechable en Docker
just release-check  # todo lo anterior, MSRV, rustdoc, cargo-semver-checks y CHANGELOG, antes de etiquetar wx-api
```

Los comandos equivalentes, uno a uno:

```sh
cargo test
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
# Comprobar el core de forma independiente, sin compilar los módulos de prueba:
cargo check -p wx-api --no-default-features
cargo test -p wx-api --all-features
cargo doc -p wx-api --all-features --no-deps --open
```

Prueba adicional contra PostgreSQL, usando un esquema temporal:

```sh
TEST_DATABASE_URL="$DATABASE_URL" cargo test postgres_cursor -- --ignored
TEST_DATABASE_URL="$DATABASE_URL" cargo test postgres_products -- --ignored
TEST_DATABASE_URL="$DATABASE_URL" cargo test postgres_list_query_plans -- --ignored
TEST_DATABASE_URL="$DATABASE_URL" cargo test -p wx-api --all-features postgres_transaction -- --ignored
# Requiere pg-schema-diff y cornucopia (o PG_SCHEMA_DIFF / CORNUCOPIA con su ruta):
TEST_DATABASE_URL="$DATABASE_URL" cargo test --test schema_tooling -- --ignored
```

`tests/architecture.rs` se ejecuta con `cargo test` y comprueba las reglas mecánicas de `AGENTS.md`: estructura de módulos, dependencias entre capas, códigos de conflicto, métricas, esquema y SQL de listados. Cada fallo indica la regla y su guía.
`schema_tooling` crea y borra su propia base: comprueba que `schema.sql` converge con pg-schema-diff en una base vacía (el plan siguiente sale vacío, sin hazards) y que `crates/database` coincide con lo que genera Cornucopia. Usar solo un servidor desechable.
`postgres_products` incluye la baja atómica de `DELETE /me`: provoca un fallo en el borrado del usuario y comprueba que no se pierde ningún producto.
`postgres_list_query_plans` comprueba el plan genérico de todas las consultas `list_*`: el cursor debe llegar al índice y no debe haber ordenaciones ni recorridos completos.

- [Autenticación, configuración y seguridad](docs/ai/authentication.md)
- [Paginación, cursores y clave HMAC](docs/ai/pagination.md)
- [Esquema de base de datos y pg-schema-diff](docs/ai/database-schema.md)
- [Criterios del proyecto](AGENTS.md)
- [Autoría y responsabilidad: la IA es una herramienta](CONTRIBUTING.md)
