# wx-api — Wixet API

Infraestructura reutilizable para APIs Axum: arranque HTTP/Lambda con parada ordenada, trazas estructuradas, métricas OpenTelemetry, CORS, autenticación con usuario local hidratado, validación, errores comunes, conexión PostgreSQL, salud y paginación firmada. El paquete Cargo se llama `wx-api` y se importa como `wx_api`.

## Guías

- [`guides::configuration`]: features, variables, TLS, observabilidad, salud, parada ordenada y ciclo de arranque.
- [`guides::authentication`]: contratos de identidad, providers, JWKS y seguridad.
- [`guides::pagination`]: keyset, contexto de cursores y HMAC.
- [`guides::errors`]: qué error devolver (`404`, `403`, `409`, `422`) y cómo detectar conflictos sin carreras.
- [`guides::metrics`]: métricas OpenTelemetry del core, configuración y métricas de negocio.
- [`guides::metrics_export`]: cómo se exportan las métricas (OTLP o CloudWatch EMF), Lambda, coste y rendimiento.
- [`guides::transactions`]: atomicidad, orden de decisión y `database::transaction`.
- [`guides::application_structure`]: organización de aplicaciones, responsabilidades y composición.

## API de composición

[`run`] prepara los recursos y llama una vez al factory de la aplicación. Este recibe [`Resources`], construye sus repositorios y resolver local, y devuelve [`Application`]. La biblioteca instala las trazas, la autenticación, las capas comunes ([`observability`]), `/openapi.json` y los endpoints de salud, comprueba la conexión y ejecuta el runtime configurado.

[`Resources::auth_service`] construye el provider seleccionado con el [`auth::UserResolver`] de la aplicación. [`Application::into_router`] permite probar el router compuesto sin abrir un listener.

La biblioteca no incluye modelos, consultas, gestión del esquema, autorización de negocio ni aprovisionamiento propios de una aplicación. Tampoco proporciona un CRUD universal.

## Ejemplo y documentación local

El paquete incluye `examples/minimal.rs`: un `main`, un factory y un resolver que devuelve `None` deliberadamente. `/me` exige usuario local, pero devuelve `403` con una identidad válida mientras no se sustituya ese resolver por una implementación real. El ejemplo declara la operación y su seguridad en OpenAPI; `/health` lo aporta el core.

```sh
cargo doc -p wx-api --all-features --no-deps --open
cargo check -p wx-api --example minimal --features auth-better-auth-jwt
```

No hay provider predeterminado ni carga automática de `.env`. Compilar todas las features también selecciona el runtime Lambda; para ejecutar HTTP local, activar únicamente `auth-better-auth-jwt`.

Los archivos de estas guías se incluyen en el paquete y se incorporan a rustdoc durante la compilación. Si se publica en un registro compatible con docs.rs, la misma documentación puede generarse allí; este paquete todavía no se ha publicado.
