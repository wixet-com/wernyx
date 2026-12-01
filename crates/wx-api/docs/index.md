# wx-api — Wixet API

Infraestructura reutilizable para APIs Axum: arranque HTTP/Lambda con parada ordenada, trazas estructuradas, métricas OpenTelemetry, CORS, autenticación con usuario local hidratado, validación, errores comunes, conexión PostgreSQL, salud y paginación firmada. El paquete Cargo se llama `wx-api` y se importa como `wx_api`.

## Guías

- [`guides::components`]: componentes que declara el `main` (base de datos, cursores, autenticación) y errores de compilación.
- [`guides::configuration`]: features, variables, TLS, observabilidad, salud, parada ordenada y ciclo de arranque.
- [`guides::authentication`]: contratos de identidad, verificador JWT (Better Auth, Cognito o genérico), providers propios y seguridad.
- [`guides::pagination`]: keyset, contexto de cursores y HMAC.
- [`guides::errors`]: qué error devolver (`404`, `403`, `409`, `422`), cómo detectar conflictos sin carreras, qué hace el núcleo con los errores técnicos (`500`/`503`, logs sin datos de filas, backtrace) y los errores de arranque.
- [`guides::metrics`]: métricas OpenTelemetry del core, configuración y métricas de negocio.
- [`guides::metrics_export`]: cómo se exportan las métricas (OTLP o CloudWatch EMF), Lambda, coste y rendimiento.
- [`guides::transactions`]: atomicidad, orden de decisión y `database::transaction`.
- [`guides::application_structure`]: organización de aplicaciones, responsabilidades y composición.
- [`guides::mcp`]: servidor MCP con OAuth (feature `mcp`): modelo de amenazas, diseño de tools, configuración del servidor de autorización y pruebas.

## API de composición

[`run`] recibe los [`Components`] que declara el `main`, los construye y valida, y llama una vez al factory de la aplicación. Este recibe [`Resources`] con solo lo declarado (usar algo no declarado no compila), construye sus repositorios y resolver local, y devuelve [`Application`]. La biblioteca instala las trazas, las capas comunes ([`observability`]), `/openapi.json` y los endpoints de salud, comprueba la conexión si se declaró la base de datos y ejecuta el runtime configurado. Ver [`guides::components`].

[`Resources::auth_service`] construye el provider seleccionado con el [`auth::UserResolver`] de la aplicación; el servicio viaja en el estado de los routers que usan [`auth::CurrentUser`] u [`auth::OptionalUser`]. Con la feature `mcp`, [`Resources::mcp`] construye un servidor MCP con las tools de la aplicación y [`Application::with_mcp`] lo sirve en `/mcp`; ver [`guides::mcp`]. [`Application::into_router`] permite probar el router compuesto sin abrir un listener.

La biblioteca no incluye modelos, consultas, gestión del esquema, autorización de negocio ni aprovisionamiento propios de una aplicación. Tampoco proporciona un CRUD universal.

## Ejemplo y documentación local

El paquete incluye `examples/minimal.rs`: un `main`, un factory y un resolver que devuelve `None` deliberadamente. `/me` exige usuario local, pero devuelve `403` con una identidad válida mientras no se sustituya ese resolver por una implementación real. El ejemplo declara la operación y su seguridad en OpenAPI; `/health` lo aporta el core.

`examples/better_auth.rs` y `examples/cognito.rs` se ejecutan contra un emisor real. Cada uno documenta la configuración del emisor, las variables de entorno, cómo obtener un token y la petición a `/me`. Su resolver en memoria da de alta en el primer acceso con `name` y `email` y enlaza por issuer + subject. Sirve solo de ejemplo: no persiste ni se comparte entre instancias.

```sh
cargo doc -p wx-api --all-features --no-deps --open
cargo check -p wx-api --example minimal --features auth-better-auth-jwt
cargo run -p wx-api --example better_auth --features auth-better-auth-jwt  # con AUTH_* del ejemplo
cargo run -p wx-api --example cognito --features auth-cognito              # con AUTH_COGNITO_*
```

La aplicación importa Axum desde `wx_api::axum` y mantiene utoipa y validator con la misma versión que `wx-api`, porque sus derives los necesitan directamente. Ver «Dependencias de la API pública» en [`guides::application_structure`](crate::guides::application_structure).

No hay provider predeterminado ni carga automática de `.env`. Las features solo añaden capacidades: el runtime (HTTP o Lambda) se elige al arrancar, según el entorno; ver [`guides::configuration`](crate::guides::configuration).

Los archivos de estas guías se incluyen en el paquete y se incorporan a rustdoc durante la compilación. Si se publica en un registro compatible con docs.rs, la misma documentación puede generarse allí; este paquete todavía no se ha publicado.
