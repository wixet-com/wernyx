# Configuración y arranque

## Features

Las features predeterminadas están vacías. Cada aplicación declara las que necesita o las reenvía desde sus propias features. Las features solo **añaden** capacidades: ninguna quita código ni cambia el comportamiento de otra, así que activarlas todas es seguro.

| Feature | Comportamiento |
|---|---|
| `auth-jwt` | Verificador JWT/JWKS genérico (`AUTH_PROVIDER=jwt`): EdDSA, RS256 o ES256, uno solo y fijado por configuración |
| `auth-better-auth-jwt` | Preset de Better Auth (`AUTH_PROVIDER=better-auth-jwt`, EdDSA/Ed25519). Incluye `auth-jwt` |
| `auth-cognito` | Preset de Amazon Cognito (`AUTH_PROVIDER=cognito`, RS256). Incluye `auth-jwt` |
| `runtime-lambda` | Añade el runtime de AWS Lambda. El servidor HTTP sigue compilado; cuál se usa se decide al arrancar (ver [Runtime](#runtime)) |
| `auth-aws-gateway` | Consume el contexto autenticado de HTTP API v2. Incluye `runtime-lambda`, porque ese contexto solo llega en invocaciones de Lambda, sin activar el verificador JWT directo |
| `otel` | SDK de OpenTelemetry y exportadores de métricas OTLP/HTTP o CloudWatch EMF (`OTEL_METRICS_EXPORTER`); ver [`guides::metrics`](crate::guides::metrics) y [`guides::metrics_export`](crate::guides::metrics_export). En Lambda exporta además al terminar cada invocación |
| `test-util` | Utilidades para pruebas de la aplicación ([`metrics::testing`](crate::metrics::testing)). Solo en `[dev-dependencies]` |

El provider se selecciona con `AUTH_PROVIDER`. Debe existir, ser válido y estar compilado; no hay fallback. Compilar varios providers no hace que se prueben alternativamente.

## Runtime

`run` sirve HTTP o atiende invocaciones de Lambda. Se decide en cada arranque, no al compilar:

| Entorno | Runtime |
|---|---|
| `WX_RUNTIME=http` | Servidor HTTP, aunque exista `AWS_LAMBDA_RUNTIME_API` |
| `WX_RUNTIME=lambda` | Lambda; sin `runtime-lambda` compilado, el arranque falla |
| `WX_RUNTIME` sin definir y `AWS_LAMBDA_RUNTIME_API` presente | Lambda; sin `runtime-lambda` compilado, el arranque falla |
| `WX_RUNTIME` sin definir y sin `AWS_LAMBDA_RUNTIME_API` | Servidor HTTP |

Lambda define `AWS_LAMBDA_RUNTIME_API` en todas las funciones, y emuladores como `cargo lambda watch` también: en los despliegues normales no hay que configurar nada. Cualquier otro valor de `WX_RUNTIME` impide el arranque, y elegir Lambda en un binario sin ese runtime nunca cae a HTTP en silencio. El arranque registra el runtime elegido (`runtime` en el evento «Runtime seleccionado»).

`WX_RUNTIME=http` sirve para [Lambda Web Adapter](https://github.com/awslabs/aws-lambda-web-adapter), que ejecuta un servidor HTTP dentro de Lambda con `AWS_LAMBDA_RUNTIME_API` presente. Ese modo no admite `AUTH_PROVIDER=aws-gateway`: el contexto del authorizer solo llega a las invocaciones nativas y las cabeceras que añade el adaptador las podría enviar cualquier cliente. `aws-gateway` fuera del runtime Lambda impide el arranque.

Lo que cambia según el runtime elegido:

| | HTTP | Lambda |
|---|---|---|
| `PORT`, `SHUTDOWN_TIMEOUT_SECONDS` | Se validan y se usan | Se ignoran |
| Métricas de estado (peticiones en curso, pool) | Sí | No; ver [`guides::metrics`](crate::guides::metrics) |
| Atributos `cloud.*` y `faas.*` en las métricas | No | Sí |
| Exportación de métricas | Periódica y al parar | Además, al terminar cada invocación |

Un binario con `runtime-lambda` funciona en ambos sitios. Tener los dos runtimes no cuesta nada por petición: se elige una vez al arrancar. El servidor HTTP añade unos 360 KB a un binario de Lambda, pero nunca se ejecuta y no consume memoria ni arranque apreciables; para contenedores puede omitirse la feature.

## Variables comunes

| Variable | Contrato |
|---|---|
| `DATABASE_URL` | Obligatoria si el `main` declara `.database()`; URL `postgres://` o `postgresql://` de la base propia de la aplicación |
| `DATABASE_POOL_MAX_SIZE` | Con `.database()`: conexiones máximas del pool, rango 1–500. Por defecto 20 con HTTP y 2 con Lambda (una invocación a la vez por instancia) |
| `DATABASE_POOL_TIMEOUT_SECONDS` | Con `.database()`: espera máxima por una conexión libre, 5 por defecto, rango 1–60. Agotada, la operación falla con un error interno en lugar de esperar al límite de la petición |
| `CURSOR_HMAC_KEY` | Obligatoria si declara `.cursors()`; 32 bytes aleatorios codificados en Base64 estándar, persistentes y sin valor por defecto |
| `AUTH_PROVIDER` | Obligatoria si declara `.auth()`: `better-auth-jwt`, `cognito`, `jwt` o `aws-gateway` (este, solo con el runtime Lambda) |
| `WX_RUNTIME` | Opcional: `http` o `lambda`. Sin definir, se detecta; ver [Runtime](#runtime) |
| `PORT` | Solo HTTP: 3000 por defecto, entero 1–65535; inválido impide el arranque. Lambda lo ignora |
| `LOG_FORMAT` | `json` (por defecto) o `text`; cualquier otro valor impide el arranque |
| `RUST_LOG` | Directivas de `tracing` (`info` por defecto, p. ej. `info,wx_api=debug`); inválidas impiden el arranque |
| `REQUEST_TIMEOUT_SECONDS` | 30 por defecto, rango 1–900; también se aplica en Lambda |
| `SHUTDOWN_TIMEOUT_SECONDS` | Solo HTTP: 30 por defecto, rango 1–300. Lambda lo ignora |
| `CORS_ALLOWED_ORIGINS` | Orígenes de navegador permitidos, separados por comas. Sin definir: sin cabeceras CORS. Ver [CORS](#cors) |
| `OTEL_*` | Solo con la feature `otel`; ver [`guides::metrics`](crate::guides::metrics) |

Las variables de un componente no declarado no se leen; ver [`guides::components`](crate::guides::components). Con `database_with(...)` o `cursors_with(...)` la configuración llega desde código y tampoco se leen las variables de ese componente; ver «Configuración desde código» en esa guía.

El tamaño del pool multiplica las conexiones: instancias × `DATABASE_POOL_MAX_SIZE` no debe superar `max_connections` de PostgreSQL (100 por defecto), dejando margen para administración y despliegues. En Lambda, cada entorno de ejecución concurrente es una instancia; con mucha concurrencia, usar RDS Proxy o un pooler.

No se carga `.env` automáticamente: exportar las variables o usar la herramienta de ejecución elegida. No registrar credenciales, tokens, claves ni URLs de conexión completas. La configuración específica de una aplicación pertenece a su bootstrap, no a la biblioteca.

## Observabilidad, límites y salud

`run` instala un subscriber global de `tracing` antes de leer el resto de la configuración y escribe en stdout. Las capas adicionales de la aplicación (errores a un servicio externo, trazas) se declaran con `Components::tracing_layer` y se suman a los logs del core; ver [`guides::components`](crate::guides::components). Si la aplicación instaló un subscriber propio antes de llamar a `run`, se respeta y el core no añade el suyo. En JSON, cada línea es un evento con los campos del span de la petición; usar `text` solo para desarrollo local.

Todas las rutas registradas por la aplicación, y `/openapi.json`, pasan por estas capas, de fuera hacia dentro:

| Capa | Comportamiento |
|---|---|
| CORS | Solo con `CORS_ALLOWED_ORIGINS`. Responde los preflight sin llegar a la aplicación y añade las cabeceras a todas las respuestas, también a los errores |
| Identificador de petición | Reutiliza `x-request-id` si tiene 1–128 caracteres `[A-Za-z0-9._:-]`; si no, genera un UUID. Lo devuelve en la respuesta y queda en `observability::RequestId` |
| Métricas | Duración y peticiones en curso con atributos acotados; ver [`guides::metrics`](crate::guides::metrics) |
| Traza | Un span `http_request` con `method`, `route` (plantilla), `path`, `request_id` y `user_id` (UUID local, solo si un extractor hidrató al usuario). Evento `INFO` con estado y latencia; los `5xx` se registran como `ERROR` |
| Captura de pánicos | Responde `500 internal_error` genérico; el hook de pánico registra mensaje y ubicación |
| Límite de tiempo | Pasado `REQUEST_TIMEOUT_SECONDS`, cancela el handler y responde `503` con `code: "request_timeout"` |

Las trazas **nunca** registran cabeceras, query string ni cuerpos: pueden contener credenciales, cursores, filtros con datos personales o PII. No añadirlos en capas propias. `x-request-id` lo puede enviar el cliente: sirve para correlacionar, no prueba procedencia ni identidad. El límite de tiempo cubre hasta que el handler devuelve la respuesta, no el envío de cuerpos en streaming.

Los errores internos (`ApiError::Internal`) se registran como `ERROR` con su cadena de causas, sin `DETAIL` ni `HINT` de PostgreSQL (contienen valores de filas), dentro del span de la petición, y con backtrace si se arrancó con `RUST_LIB_BACKTRACE=1`. El cliente solo recibe el mensaje genérico. Si la causa es que PostgreSQL no está disponible, se registra como `WARN` y se responde `503 service_unavailable`. Ver «Errores técnicos» en [`guides::errors`](crate::guides::errors).

El core reserva estas rutas públicas; la aplicación no debe registrarlas:

| Ruta | Uso |
|---|---|
| `GET /health` | Liveness: responde `200 {"status":"ok"}` sin consultar dependencias, para que una caída de PostgreSQL no provoque reinicios en cascada |
| `GET /health/ready` | Readiness: `SELECT 1` con un límite de 2 s; `503 {"status":"unavailable"}` si falla. Solo la añade `run`, porque necesita el pool |
| `GET /openapi.json` | Documento OpenAPI compuesto |

Las sondas de salud quedan fuera de OpenAPI, de las trazas por petición y del límite general. Exponerlas en un gateway público es una decisión de despliegue.

### CORS

Desactivado por defecto: sin `CORS_ALLOWED_ORIGINS`, la API no añade cabeceras y los navegadores bloquean las peticiones de otros orígenes. Los clientes que no son navegadores no se ven afectados: CORS no es un control de acceso.

`CORS_ALLOWED_ORIGINS=https://app.example.com,http://localhost:5173` enumera orígenes exactos en forma canónica: esquema `http` o `https`, host en minúsculas, puerto solo si no es el predeterminado, sin ruta ni barra final. Un valor no canónico, vacío entre comas o `*` impide el arranque, porque nunca coincidiría con el `Origin` que envía el navegador o abriría la API a cualquier web.

| Cabecera | Valor |
|---|---|
| `Access-Control-Allow-Origin` | El origen recibido, si está en la lista; `Vary: origin` |
| `Access-Control-Allow-Methods` | `GET, POST, PUT, PATCH, DELETE` |
| `Access-Control-Allow-Headers` | `authorization, content-type, x-request-id` |
| `Access-Control-Expose-Headers` | `x-request-id` |
| `Access-Control-Max-Age` | 600 s |

No se envía `Access-Control-Allow-Credentials`: la autenticación usa `Authorization: Bearer`, no cookies. Si un gateway (por ejemplo, la configuración CORS de API Gateway HTTP API) ya gestiona CORS, no definir la variable: configurarlo en un solo sitio evita cabeceras duplicadas o contradictorias.

### Parada ordenada

Con el runtime HTTP, SIGTERM o Ctrl+C dejan de aceptar conexiones nuevas, esperan a las peticiones en curso hasta `SHUTDOWN_TIMEOUT_SECONDS`, cierran el resto y después el pool. Con `otel`, exportan también las últimas métricas. El proceso termina con código 0 en ambos casos y el agotamiento del plazo se registra como `WARN`. El periodo de gracia del orquestador (por ejemplo `terminationGracePeriodSeconds`) debe ser mayor que ese plazo. En Lambda, el ciclo de vida lo gestiona el runtime de AWS.

## Verificador JWT

`jwt`, `better-auth-jwt` y `cognito` comparten verificador; su contrato de seguridad está en [`guides::authentication`](crate::guides::authentication). Toda la configuración se valida al arrancar, antes de descargar el JWKS o conectar a la base de datos. Variables comunes:

| Variable | Contrato |
|---|---|
| `AUTH_JWKS_CACHE_SECONDS` | 300 por defecto, rango 5–3600 |
| `AUTH_HTTP_TIMEOUT_SECONDS` | 5 por defecto, rango 1–60 segundos |

### Better Auth

Requiere `auth-better-auth-jwt` y `AUTH_PROVIDER=better-auth-jwt`. El algoritmo es fijo: EdDSA con Ed25519.

| Variable | Contrato |
|---|---|
| `AUTH_ISSUER` | Obligatoria; valor exacto de `iss` esperado |
| `AUTH_AUDIENCE` | Obligatoria; audience que debe contener `aud` |
| `AUTH_JWKS_URL` | Obligatoria; endpoint confiable de claves públicas |

### Amazon Cognito

Requiere `auth-cognito` y `AUTH_PROVIDER=cognito`. Issuer, JWKS y algoritmo (RS256) se derivan del user pool.

| Variable | Contrato |
|---|---|
| `AUTH_COGNITO_USER_POOL_ID` | Obligatoria; `<región>_<id>`, p. ej. `eu-west-1_AbCdEf123` |
| `AUTH_COGNITO_CLIENT_ID` | Obligatoria; app client cuyos tokens acepta la API |
| `AUTH_COGNITO_TOKEN_USE` | Obligatoria: `access` (comprueba `client_id`) o `id` (comprueba `aud`). Sin valor por defecto: decide qué perfil llega para aprovisionar |

### Genérico

Requiere `auth-jwt` y `AUTH_PROVIDER=jwt`.

| Variable | Contrato |
|---|---|
| `AUTH_JWT_ALGORITHM` | Obligatoria: `EdDSA`, `RS256` o `ES256`, exacto y sin valor por defecto |
| `AUTH_ISSUER` | Obligatoria; valor exacto de `iss` esperado |
| `AUTH_AUDIENCE` | Obligatoria; audience que debe contener `aud` |
| `AUTH_JWKS_URL` | Obligatoria; endpoint confiable de claves públicas |
| `AUTH_JWT_NAME_CLAIM`, `AUTH_JWT_EMAIL_CLAIM` | Claims del perfil opcional; `name` y `email` por defecto |

Para comprobar `client_id` en lugar de `aud` o exigir otros claims, construir [`JwtProvider`](crate::auth::providers::jwt::JwtProvider) en `build_app`; ver [`guides::authentication`](crate::guides::authentication).

Para verificar JWT dentro de Lambda, combinar `runtime-lambda` con la feature del provider (`auth-better-auth-jwt`, `auth-cognito` o `auth-jwt`). No configurar a la vez un authorizer JWT nativo incompatible con esos tokens.

## Contexto de AWS Gateway

Requiere `auth-aws-gateway` y `AUTH_PROVIDER=aws-gateway`.

| Variable | Contrato |
|---|---|
| `AUTH_ISSUER` | Obligatoria; issuer esperado |
| `AUTH_AWS_API_ID` | Obligatoria; API HTTP permitida |
| `AUTH_AWS_ACCOUNT_ID` | Obligatoria; cuenta AWS permitida |

Issuer y audience deben configurarse también en el authorizer. `AUTH_AUDIENCE`, `AUTH_JWKS_URL` y la caché local no configuran ese authorizer. La aplicación no debe interpretar estos parámetros como un despliegue de recursos AWS: IAM, authorizer, rutas y conectividad se configuran fuera de la biblioteca.

## PostgreSQL y TLS

Se aceptan URLs PostgreSQL, no cadenas keyword como `host=... user=...`. El parser de PostgreSQL interpreta la conexión y el pool aplica esta política explícita:

| `sslmode` en la URL | Comportamiento |
|---|---|
| Ausente o `disable` | Sin TLS |
| `require` | TLS obligatorio con validación de certificado y nombre del servidor |

`prefer`, modos desconocidos y parámetros duplicados se rechazan. No hay fallback a texto plano ni selección por hostname. Para una base remota que deba cifrarse, declarar `sslmode=require`; que un host sea remoto no activa TLS automáticamente.

Se usan raíces públicas de Mozilla y un provider Rustls explícito. No hay configuración de CA privadas, certificados de cliente ni opción para desactivar verificación. Una aplicación que necesite esas capacidades debe ampliar su integración, no ignorar errores de certificado. Las credenciales especiales de una URL deben codificarse correctamente.

## Ciclo de arranque

`run(components, build_app)` elige el [runtime](#runtime), valida la configuración de los componentes declarados (crea el pool sin conectar), la configuración HTTP común e instala el proveedor de métricas si se compiló `otel`. Cualquier error de configuración detiene el arranque antes de ejecutar código de la aplicación con [`Error::Configuration`](crate::Error::Configuration), que indica la variable sin mostrar su valor. Los demás fallos de arranque tienen su propia variante (PostgreSQL o emisor de tokens no disponibles, error de `build_app`, runtime); ver «Errores de arranque» en [`guides::errors`](crate::guides::errors). Después entrega `Resources` al factory, que construye repositorios, llama a `resources.auth_service(resolver).await?` si declaró `.auth()` y devuelve `Application`. El verificador directo descarga un JWKS utilizable cuando se construye su servicio. Por último, `run` avisa (`WARN`) de cada componente declarado que el factory no pidió, comprueba PostgreSQL si se declaró `.database()` y compone el router con las capas comunes, OpenAPI y `/health`.

`Application::into_router` aplica las mismas capas con los valores por defecto (sin CORS, métricas sobre el proveedor global) e incluye `/health` (`/health/ready` sin comprobación de base), para probar el comportamiento real sin listener.

La biblioteca no crea ni modifica el esquema, no genera SQL y no comprueba tablas al arrancar. La comprobación de conexión ejecuta `SELECT 1`. La aplicación es responsable de preparar su esquema y aportar rutas coherentes con su documento OpenAPI.
