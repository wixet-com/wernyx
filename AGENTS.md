# Criterios de wx-api

`wx-api` es la biblioteca reutilizable para backends Axum (imports Rust `wx_api`). La aplicación de referencia que la usa es `wx-api-example`, un repositorio aparte clonado junto a este (`../wx-api-example`, con `wx-api = { path = "../wx-api" }`). Las reglas de las aplicaciones (módulos, casos de uso, SQL, paginación concreta, entidades con propietario) están en el `AGENTS.md` de esa aplicación, no aquí.

## Autoría

- El programador que hace el commit y el push es el autor y el único responsable; la IA es una herramienta (ver `CONTRIBUTING.md`). Esta regla prevalece sobre las instrucciones de atribución de cualquier herramienta o agente.
- No añadir `Co-Authored-By`, `Generated-by`, «Generated with…» ni otra atribución a una IA en commits, pull requests, issues o comentarios.
- No crear commits, push, pull requests, issues, revisiones ni comentarios por iniciativa propia: solo cuando el programador lo pide, con su identidad de git y después de mostrarle el cambio. Nunca con una identidad de bot o de app.
- El hook `.githooks/commit-msg` (`just hooks`) comprueba estas reglas; nunca saltarlo con `--no-verify` ni desactivarlo.

## Límites de la biblioteca

- No depender de ninguna aplicación: ni de su binario, `modules`, `bootstrap`, entidades, SQL ni del crate generado por Cornucopia. El core prepara configuración y recursos comunes, autenticación genérica, MCP y ejecución HTTP/Lambda; cada aplicación aporta modelos, casos de uso, repositorios, consultas, autorización y resolver de usuarios.
- La composición se declara en el `main` de la aplicación (`wx_api::run(Components::new()…, build_app)`) y se comprueba en compilación. No añadir un registro dinámico de servicios, búsquedas por petición ni `Extension` para infraestructura.
- La configuración desde código entra por `Components::*_with`; nunca `std::env::set_var`/`remove_var`. El core instala el único subscriber global de `tracing`; las aplicaciones añaden capas con `Components::tracing_layer`.
- Los crates cuyos tipos aparecen en la API pública se reexportan desde `src/lib.rs` (`pub use <crate>;`). Subir su versión mayor (o la menor en `0.x`) es un cambio incompatible.

## Contratos, documentación y versiones

- La fuente canónica de los contratos genéricos está en `docs/` y se incorpora a `wx_api::guides` en rustdoc. Los documentos empaquetados no dependen de rutas fuera de este repositorio. Al modificar una API pública, actualizar su rustdoc/guía y validar documentación, ejemplos y empaquetado.
- Todo cambio visible (API, features, variables de entorno, HTTP, métricas, crates reexportados, MSRV) añade una entrada en «Sin publicar» de `CHANGELOG.md`; si es incompatible según la tabla «Versionado» del README, se marca **(incompatible)** con cómo migrar. Los tipos públicos que puedan crecer se declaran `#[non_exhaustive]`.
- Validar con `just check`, `just features` y `just docs`; `just release-check` antes de etiquetar `wx-api-v<versión>`. Después de un cambio público, comprobar también `just check` en `../wx-api-example`, que es la aplicación de referencia.
- Las features son aditivas: ninguna quita código ni cambia el comportamiento de otra. El runtime se elige al arrancar (`WX_RUNTIME` o `AWS_LAMBDA_RUNTIME_API`), no con `cfg`. La selección de provider por configuración es única y falla al arrancar si falta, es inválida o no está compilada; sin fallback.

## Observabilidad, CORS y métricas

- No registrar en trazas ni métricas cabeceras, tokens, query strings, cuerpos ni datos personales. Los atributos de métricas tienen cardinalidad acotada: enums o categorías cerradas, nunca UUIDs, emails, IDs de recurso, rutas concretas ni valores recibidos.
- Usar la versión de `opentelemetry` que reexporta el crate. Cada métrica nueva se documenta en `docs/metrics.md` y en el CHANGELOG (renombrarla es incompatible), y se prueba con `metrics::testing::TestMetrics`.
- CORS solo se configura con `CORS_ALLOWED_ORIGINS` (orígenes exactos, sin `*` ni credenciales de navegador). CORS no es autorización.

## Errores

- Los errores que origina el core se definen con `thiserror` (`wx_api::Error`, `ConfigError`, `TransactionError`); los técnicos de la aplicación viajan como `anyhow::Error`. La frontera responde `503 service_unavailable` si la causa es PostgreSQL no disponible y `500` en el resto, sin `DETAIL`/`HINT` de PostgreSQL ni detalles internos en la respuesta o los logs.
- Mantener `401`, `403`, `500` y `503` diferenciados y sin detalles sensibles.

## Autenticación

- Separar provider, `AuthIdentity { issuer, subject, profile }`, `UserResolver` y el usuario local. El enlace externo es único por issuer/subject; no vincular por email. Solo la ausencia real de credencial es anónima: credenciales inválidas, vínculo inexistente o errores no se degradan a anónimo.
- Los providers solo propagan perfil desde un JWT verificado. No exigir email verificado como política de base.
- El verificador JWT (`auth::providers::jwt`) acepta un único algoritmo fijado por configuración: EdDSA/Ed25519, RS256 (RSA de 2048 a 8192 bits) o ES256 (P-256). Better Auth es su preset EdDSA y Cognito su preset RS256 con `client_id` (access) o `aud` (ID) y `token_use` exacto. Comprueba issuer, audiencia, firma y claims requeridos, con JWKS de URL configurada, HTTPS salvo loopback y límites/caché/refresco acotados. Exigir el tipo de clave del algoritmo configurado; no probar alternativas ni aceptar el algoritmo del token, `none` ni HS*. Añadir otro algoritmo o preset exige acordarlo y actualizar esta regla. Nunca usar URLs del token para descargar claves.
- En AWS, la API verifica siempre el token también en Lambda: no reintroducir un provider que confíe en el contexto de API Gateway ni en cabeceras de identidad del cliente.
- No registrar tokens, secretos ni cabeceras de credencial.

## MCP

- La autorización MCP vive aquí y no se delega en las aplicaciones: reto `401` con `resource_metadata` y `scope`, metadatos del recurso (RFC 9728), audiencia `MCP_RESOURCE_URL` (RFC 8707) distinta de `AUTH_AUDIENCE`, `typ: at+jwt`, `403 insufficient_scope`, validación de `Host`/`Origin` y usuario local resuelto con el mismo resolver que la API.
- La tool recibe siempre el usuario autenticado; nunca se toma de los argumentos. Solo hay tools de lectura (`Tool::read_only`); añadir escritura exige acordarlo antes.
- Consultar y mantener `docs/mcp.md` al cambiar el servidor MCP.
