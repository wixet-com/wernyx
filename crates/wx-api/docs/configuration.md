# Configuración y arranque

## Features

Las features predeterminadas están vacías. Cada aplicación declara las que necesita o las reenvía desde sus propias features.

| Feature | Comportamiento |
|---|---|
| `auth-better-auth-jwt` | Verificación JWT EdDSA/Ed25519 mediante JWKS; incorpora las dependencias del verificador directo |
| `runtime-lambda` | Ejecuta Lambda en lugar de abrir un listener HTTP |
| `auth-aws-gateway` | Consume el contexto autenticado de HTTP API v2 y activa `runtime-lambda`, sin activar el verificador JWT directo |
| `otel` | SDK de OpenTelemetry y exportadores de métricas OTLP/HTTP o CloudWatch EMF (`OTEL_METRICS_EXPORTER`); ver [`guides::metrics`](crate::guides::metrics) y [`guides::metrics_export`](crate::guides::metrics_export). Con `runtime-lambda` exporta al terminar cada invocación |
| `test-util` | Utilidades para pruebas de la aplicación ([`metrics::testing`](crate::metrics::testing)). Solo en `[dev-dependencies]` |

El provider se selecciona con `AUTH_PROVIDER`. Debe existir, ser válido y estar compilado; no hay fallback. Compilar varios providers no hace que se prueben alternativamente. Activar todas las features incluye Lambda y no es la forma de ejecutar un servidor HTTP local.

## Variables comunes

| Variable | Contrato |
|---|---|
| `DATABASE_URL` | Obligatoria; URL `postgres://` o `postgresql://` de la base propia de la aplicación |
| `CURSOR_HMAC_KEY` | Obligatoria; 32 bytes aleatorios codificados en Base64 estándar, persistentes y sin valor por defecto |
| `AUTH_PROVIDER` | Obligatoria: `better-auth-jwt` o `aws-gateway` |
| `PORT` | Solo HTTP: 3000 por defecto, entero 1–65535; inválido impide el arranque. Lambda lo ignora |
| `LOG_FORMAT` | `json` (por defecto) o `text`; cualquier otro valor impide el arranque |
| `RUST_LOG` | Directivas de `tracing` (`info` por defecto, p. ej. `info,wx_api=debug`); inválidas impiden el arranque |
| `REQUEST_TIMEOUT_SECONDS` | 30 por defecto, rango 1–900; también se aplica en Lambda |
| `SHUTDOWN_TIMEOUT_SECONDS` | Solo HTTP: 30 por defecto, rango 1–300. Lambda lo ignora |
| `CORS_ALLOWED_ORIGINS` | Orígenes de navegador permitidos, separados por comas. Sin definir: sin cabeceras CORS. Ver [CORS](#cors) |
| `OTEL_*` | Solo con la feature `otel`; ver [`guides::metrics`](crate::guides::metrics) |

No se carga `.env` automáticamente: exportar las variables o usar la herramienta de ejecución elegida. No registrar credenciales, tokens, claves ni URLs de conexión completas. La configuración específica de una aplicación pertenece a su bootstrap, no a la biblioteca.

## Observabilidad, límites y salud

`run` instala un subscriber global de `tracing` antes de leer el resto de la configuración y escribe en stdout. Si la aplicación instaló uno propio antes de llamar a `run`, se respeta. En JSON, cada línea es un evento con los campos del span de la petición; usar `text` solo para desarrollo local.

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

Los errores internos (`ApiError::Internal`) se registran como `ERROR` con su cadena de causas completa, dentro del span de la petición. El cliente solo recibe el mensaje genérico.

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

## Verificador directo de Better Auth

Requiere `auth-better-auth-jwt` y `AUTH_PROVIDER=better-auth-jwt`.

| Variable | Contrato |
|---|---|
| `AUTH_ISSUER` | Obligatoria; valor exacto de `iss` esperado |
| `AUTH_AUDIENCE` | Obligatoria; audience que debe contener `aud` |
| `AUTH_JWKS_URL` | Obligatoria; endpoint confiable de claves públicas |
| `AUTH_JWKS_CACHE_SECONDS` | 300 por defecto, rango 5–3600 |
| `AUTH_HTTP_TIMEOUT_SECONDS` | 5 por defecto, rango 1–60 segundos |

El algoritmo es fijo: EdDSA con Ed25519. No se necesitan claves privadas ni `BETTER_AUTH_SECRET`. El JWT del plugin y la cookie de sesión son credenciales diferentes; usar el JWT como Bearer. `iss`, `aud` y la ruta del JWKS no tienen por qué ser la misma URL: comprobar el contrato del emisor sin desactivar su validación.

Para verificar JWT dentro de Lambda, combinar `runtime-lambda` y `auth-better-auth-jwt` manteniendo este provider. No configurar un authorizer JWT nativo incompatible con esos tokens.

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

`run(build_app)` valida la configuración común, instala el proveedor de métricas si se compiló `otel`, prepara el pool y el firmante y entrega `Resources` al factory. La aplicación construye repositorios, llama a `resources.auth_service(resolver).await` y devuelve `Application<U>`. El core comprueba PostgreSQL antes de servir y compone el router con autenticación y OpenAPI. El verificador directo descarga un JWKS utilizable cuando se construye su servicio.

`Application::into_router` aplica las mismas capas con los valores por defecto (sin CORS, métricas sobre el proveedor global) e incluye `/health`, para probar el comportamiento real sin listener.

La biblioteca no crea ni modifica el esquema, no genera SQL y no comprueba tablas al arrancar. La comprobación de conexión ejecuta `SELECT 1`. La aplicación es responsable de preparar su esquema y aportar rutas coherentes con su documento OpenAPI.
