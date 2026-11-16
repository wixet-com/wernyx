# API Axum

API Rust organizada por módulos y funcionalidades, con PostgreSQL 18, consultas generadas con Cornucopia, OpenAPI y paginación por cursor firmado.

## Políticas de organización y rutas

Los [contratos de arquitectura y persistencia](docs/ai/engineering-decisions.md) especifican el flujo handler → caso de uso → repositorio, cómo compartir modelos del módulo con las respuestas y cómo implementar consultas SQL tipadas por operación. Los handlers adaptan HTTP y los casos de uso aplican las operaciones y autorización sin depender de Axum ni de `ApiError`.

Los recursos persistidos siguen una estructura estándar: `domain/`, `application/`, `infrastructure/`, `features/` y `router.rs`. El documento incluye la plantilla y el procedimiento para añadir funcionalidades siguiendo usuarios y productos, sin redefinir la organización en cada módulo.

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
| AWS HTTP API Gateway → Lambda | `auth-aws-gateway` | `aws-gateway` | En el authorizer JWT de API Gateway |

**Se necesitan ambas cosas:** la feature incorpora el provider al binario y `AUTH_PROVIDER` selecciona su configuración al arrancar. No hay provider por defecto; `cargo run` sin una feature de autenticación no basta para arrancar la aplicación.

## Requisitos y preparación común

- Rust/Cargo recientes, compatibles con la edición 2024 y las dependencias del proyecto.
- PostgreSQL **18 o superior**: las claves primarias usan `uuidv7()`.
- OpenSSL para generar la clave de firma de cursores.
- `psql` si se usan los ejemplos de preparación de la base de datos.
- Un servicio Better Auth independiente, configurado con el plugin JWT/JWKS. Este repositorio no arranca ni instala ese servicio.

### Base de datos

Configurar la conexión de **esta API**:

```sh
export DATABASE_URL='postgres://postgres:tu_password@localhost:5432/tu_base'
```

La aplicación acepta URLs `postgres://` y `postgresql://`, no cadenas de conexión con formato `host=... user=...`. La política TLS se selecciona con `sslmode` en la URL:

| Parámetro | Conexión |
|---|---|
| Ausente o `sslmode=disable` | Sin TLS |
| `sslmode=require` | TLS obligatorio, validando certificado y nombre del servidor |

Para Neon u otro servidor remoto que requiera cifrado, incluirlo explícitamente:

```sh
export DATABASE_URL='postgres://usuario:clave@servidor.example/base?sslmode=require'
```

Si la URL ya contiene otros parámetros, añadir `&sslmode=require` en lugar de otro `?`. No se elige la política según el hostname. `prefer`, valores desconocidos y parámetros `sslmode` duplicados se rechazan; si falla TLS nunca se reintenta en texto plano. La aplicación usa certificados raíz públicos de Mozilla; no desactiva la verificación ni incorpora todavía configuración de CA privadas o certificados de cliente. Las credenciales especiales de una URL deben codificarse correctamente.

En una base nueva y vacía, crear el esquema:

```sh
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f sql/schema/schema.sql
```

En una instalación existente, no volver a ejecutar el esquema completo: aplicar **solo las migraciones pendientes**, en orden, desde `sql/migrations/`. No hay un ejecutor automático de migraciones. Por ejemplo, si todavía no se han aplicado:

```sh
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f sql/migrations/001_users_uuidv7.sql
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f sql/migrations/002_users_pagination_indexes.sql
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f sql/migrations/003_users_auth_identity.sql
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f sql/migrations/004_products.sql
```

La primera migración cambia los IDs numéricos existentes: revisar antes sus referencias y realizar una copia de seguridad. Una base creada con `schema.sql` ya tiene el esquema final y **no debe ejecutar esas migraciones después**.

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

## 1. Arrancar en local con Better Auth

### Preparar Better Auth

El servicio Better Auth debe estar ejecutándose, por ejemplo en `http://localhost:3001`, y publicar su JWKS, normalmente en `/api/auth/jwks`.

Configurar su plugin JWT con:

- Algoritmo **EdDSA con Ed25519**, predeterminado de Better Auth. El verificador directo no admite RS256 ni otros algoritmos; no requiere configuración para elegir algoritmo.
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

cargo run --no-default-features --features auth-better-auth-jwt
```

La API escucha en `http://localhost:3000`. Para usar otro puerto:

```sh
PORT=4000 cargo run --no-default-features --features auth-better-auth-jwt
```

No se carga `.env` automáticamente: las variables deben estar exportadas o ser inyectadas por tu herramienta de ejecución. El provider obtiene JWKS al arrancar; Better Auth debe estar accesible. HTTPS es obligatorio para JWKS salvo localhost/direcciones loopback durante desarrollo. No se necesita `BETTER_AUTH_SECRET` ni ninguna clave privada en esta API.

El verificador solo acepta JWT con `alg=EdDSA` y claves públicas JWKS `OKP` de curva `Ed25519`; no se prueban algoritmos alternativos si una firma falla. La descarga, caché y refresco mantienen sus límites. Un JWKS sin claves Ed25519 aplicables impide arrancar.

EdDSA se verifica dentro de la API, también si se compila con `runtime-lambda,auth-better-auth-jwt` y `AUTH_PROVIDER=better-auth-jwt`. El authorizer JWT nativo de AWS HTTP API no admite esos tokens: para usar el provider `aws-gateway`, el emisor debe ser compatible con RSA. Añadir EdDSA al verificador no modifica ese requisito de AWS.

### Variables del modo local

| Variable | Obligatoria | Valor / significado |
|---|---|---|
| `DATABASE_URL` | Sí | Conexión PostgreSQL de la API |
| `CURSOR_HMAC_KEY` | Sí | Clave persistente de 32 bytes en Base64 |
| `AUTH_PROVIDER` | Sí | **`better-auth-jwt`** |
| `AUTH_ISSUER` | Sí | Valor exacto del claim `iss` esperado |
| `AUTH_AUDIENCE` | Sí | Audience que debe contener el claim `aud` |
| `AUTH_JWKS_URL` | Sí | URL confiable del JWKS de Better Auth |
| `PORT` | No | Puerto HTTP, `3000` por defecto; rango `1–65535` |
| `AUTH_JWKS_CACHE_SECONDS` | No | Duración de caché, `300` por defecto; rango `5–3600` |
| `AUTH_HTTP_TIMEOUT_SECONDS` | No | Timeout de JWKS, `5` por defecto; rango `1–60` segundos |

### Comprobar la API

```sh
curl http://localhost:3000/openapi.json
curl 'http://localhost:3000/users?limit=20&sort=id&direction=desc'
```

`/openapi.json` devuelve la especificación JSON; no se incluye una interfaz Swagger UI.

Para `/me`, obtener primero un JWT del **plugin JWT de Better Auth** mediante su cliente (`authClient.token()`) o su endpoint `/api/auth/token`, usando una sesión válida en Better Auth. No confundirlo con la cookie de sesión o su caché JWT.

```sh
export ACCESS_TOKEN='<JWT obtenido de Better Auth>'
curl -H "Authorization: Bearer $ACCESS_TOKEN" http://localhost:3000/me
```

`/me` devuelve el usuario local y, si no existe, lo crea con los claims válidos `name` y `email`. Sin perfil suficiente para el alta devuelve `403`; sin token, `401`.

## 2. Ejecutar con AWS HTTP API Gateway y Lambda

En este modo la aplicación **no abre un puerto HTTP**. API Gateway verifica la credencial y Lambda recibe el contexto del authorizer. El binario no incluye el verificador JWT local ni su cliente JWKS.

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

Ejecutar ese binario con `cargo run` no inicia un servidor local: necesita el entorno del runtime Lambda.

### Variables de entorno de la función

Configurar estas variables **en Lambda**, no solo en la terminal de compilación:

| Variable | Obligatoria | Valor / significado |
|---|---|---|
| `DATABASE_URL` | Sí | PostgreSQL accesible desde la función |
| `CURSOR_HMAC_KEY` | Sí | Clave persistente compartida por las instancias |
| `AUTH_PROVIDER` | Sí | **`aws-gateway`** |
| `AUTH_ISSUER` | Sí | Issuer exacto de Better Auth, igual al del authorizer |
| `AUTH_AWS_API_ID` | Sí | ID de tu HTTP API, por ejemplo `abc123` |
| `AUTH_AWS_ACCOUNT_ID` | Sí | Cuenta AWS propietaria del API, 12 dígitos |

No se usan `PORT`, `AUTH_JWKS_URL` ni los parámetros de caché local. La audience se configura en el authorizer de API Gateway, no mediante `AUTH_AUDIENCE` en este provider.

### Configuración necesaria en AWS

1. Crear una **HTTP API** con integración Lambda proxy y payload **2.0**.
2. Crear un authorizer JWT con el issuer y audience del emisor. Este debe publicar las claves y discovery requeridos por AWS y emitir tokens RSA compatibles, por ejemplo RS256. Este modo requiere configurar el emisor para RSA: no acepta el JWT EdDSA predeterminado de Better Auth/Neon. Para mantener EdDSA, ejecutar el verificador directo dentro de Lambda como se explica en el modo Better Auth.
3. Asociar el authorizer a `GET /me`, `GET /products`, `POST /products`, `DELETE /products/{id}`, `GET /users/{id}/products` y a cualquier otra ruta que se proteja posteriormente en la aplicación. Las rutas públicas pueden usar autenticación `NONE`.
4. Permitir la invocación Lambda desde ese API, restringiendo `SourceArn` y `SourceAccount`. No habilitar una Function URL pública ni conceder invocación directa a actores no confiables.
5. Configurar la conectividad y secretos de PostgreSQL. Incluir `sslmode=require` en `DATABASE_URL` si se necesita TLS; sin ese parámetro la conexión no se cifra. La verificación exige un certificado confiable para el nombre de servidor de la URL.

El provider lee `requestContext.authorizer.jwt.claims`, comprueba API/cuenta/issuer y obtiene `sub`. No confía en cabeceras como `x-user-id`. Los permisos de invocación son imprescindibles: un evento JSON fabricado no acredita por sí mismo que proceda de API Gateway.

## Usuario local y rutas protegidas

`CurrentUser<AppUser>` busca en `users` el par **`auth_issuer` + `auth_subject`**, donde `auth_subject` es el ID de Better Auth enviado en `sub`. Devuelve el UUID y perfil de nuestra base, incluido el email local.

Si el vínculo no existe y la identidad verificada aporta `name` y `email` válidos, se crea automáticamente una fila: `first_name = name`, `last_name = ''` y un UUIDv7 generado por PostgreSQL. Los datos se normalizan y validan antes del alta; las peticiones concurrentes obtienen la misma cuenta. Esto funciona tanto con JWT local como con el contexto autenticado de API Gateway.

No se vincula por coincidencia de email ni se sobrescribe el perfil de una cuenta existente. Sin ambos claims no se crea una cuenta nueva (`403`), pero una cuenta ya vinculada sigue funcionando sin ellos. La migración `003_users_auth_identity.sql` deja las filas anteriores sin vincular: no se reasignan automáticamente al nuevo usuario por nombre o correo.

El alta no copia roles ni concede permisos de negocio. El correo del token no se considera verificado solo por estar firmado. Eliminar la fila local **no revoca** la identidad externa: puede volver a aprovisionarse mientras siga autenticada; los bloqueos definitivos son responsabilidad de la aplicación.

**Estado actual de las rutas:**

- `GET /me`: protegido; exige identidad válida y resuelve o crea el usuario local con su perfil.
- `GET /products`, `POST /products`, `DELETE /products/{id}`, `GET /users/{id}/products`: protegidos y limitados a los productos del usuario autenticado.
- CRUD `/users` y `GET /openapi.json`: públicos. No desplegar los CRUD de demostración sin decidir antes su política de acceso.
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

Un borrado propio devuelve `204`; un producto inexistente o ajeno devuelve el mismo `404`, sin revelar su existencia. Todas las consultas aplican el propietario en SQL, no filtrando resultados después. La relación con `users` usa `ON DELETE RESTRICT`: no se borran productos en cascada desde el CRUD público de usuarios y no hay todavía un flujo de baja de cuenta con productos.

Para una instalación existente se necesita `004_products.sql`. La base creada con `schema.sql` ya incluye productos. Las políticas públicas anteriores de `/users` no se han ampliado ni convertido en una ACL global.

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

## Pruebas y documentación técnica

```sh
cargo test
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
```

Prueba adicional contra PostgreSQL, usando un esquema temporal:

```sh
TEST_DATABASE_URL="$DATABASE_URL" cargo test postgres_cursor -- --ignored
TEST_DATABASE_URL="$DATABASE_URL" cargo test postgres_products -- --ignored
```

- [Autenticación, configuración y seguridad](docs/ai/authentication.md)
- [Paginación, cursores y clave HMAC](docs/ai/pagination.md)
- [Criterios del proyecto](AGENTS.md)
