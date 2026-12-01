# Servidor MCP

La feature `mcp` añade un servidor [Model Context Protocol](https://modelcontextprotocol.io) en `/mcp`, dentro de la misma API. Con él, un agente (Claude, ChatGPT, un IDE…) puede llamar a operaciones de la aplicación en nombre de un usuario que ha iniciado sesión. La aplicación solo escribe tools; `wx_api` se encarga del protocolo, del descubrimiento OAuth, de la verificación del token, del usuario y de los errores.

## Modelo de amenazas

| Riesgo | Defensa en `wx_api` |
|---|---|
| Acceso anónimo | Toda petición a `/mcp` exige un token: sin él, `401` con el reto OAuth. No hay métodos públicos ni modo anónimo |
| Token de otro servicio reutilizado aquí | El token debe tener `aud` igual a `MCP_RESOURCE_URL` (RFC 8707), el mismo `iss` y JWKS que `.auth()` y `typ: at+jwt` |
| Token de la API REST reutilizado en MCP, o al revés | `MCP_RESOURCE_URL` y `AUTH_AUDIENCE` deben ser distintos: el arranque falla si coinciden. Los tokens de sesión no son `at+jwt` |
| Token de máquina (`client_credentials`) | Se rechaza: el `sub` debe ser un usuario, nunca el cliente OAuth |
| Token sin permiso para MCP | `403 insufficient_scope` si falta el scope `mcp:read` |
| Identidad sin cuenta local | La resuelve el mismo `UserResolver` que la API; sin usuario, `403` |
| El agente pide datos de otro usuario | La tool recibe el usuario del token, nunca de los argumentos. Los argumentos no admiten campos desconocidos: un `owner_id` inventado es un error |
| Una web maliciosa llama desde el navegador del usuario | `Origin` ausente o incluido en `CORS_ALLOWED_ORIGINS`; si no, `403`. `Host` debe ser el de `MCP_RESOURCE_URL` (DNS rebinding) |
| Entrada maliciosa o enorme | Cuerpo máximo de 1 MiB, esquema sin propiedades adicionales, validación con `validator` antes de la tool |
| Fuga de detalles en errores | Mismos códigos que la API (`not_found`, `validation_error`…), sin valores recibidos ni causas internas |
| Escrituras no deseadas | Solo existen tools de lectura (`Tool::read_only`), anotadas como tales |

El modelo puede equivocarse o ser manipulado por el contenido que lee (*prompt injection*). Por eso la seguridad no depende de lo que el modelo decida: cada tool solo puede ver lo que el usuario del token ya podría ver en la API.

## Diseño de tools

Una tool es una tarea completa y útil para un agente, no un endpoint. No conviene exponer la API REST tal cual: el agente necesita pocas operaciones, con nombres y descripciones claros, que devuelvan lo necesario para decidir.

- Pocas tools: típicamente «buscar/filtrar» y «obtener detalle» por recurso. Una tool por endpoint satura al modelo y le hace elegir mal.
- La descripción explica qué hace, qué devuelve y cuándo usarla. Es lo que lee el modelo.
- Cada tool llama a un método de `UseCases`, igual que un handler: misma autorización y reglas de negocio. Nunca toca el repositorio.
- El propietario sale siempre del usuario (`Arc<U>`), nunca de la entrada.
- La entrada es un struct con `#[serde(deny_unknown_fields)]`, `JsonSchema` y `Validate`, normalizado al deserializar, como un DTO HTTP. Sin entrada, [`NoInput`](crate::mcp::NoInput).
- La salida es un objeto JSON (`Serialize` + `JsonSchema`); un listado se envuelve en un struct con `items`. Puede reutilizar el modelo de la API si coincide deliberadamente.
- Los errores son `ApplicationError`, que llegan al agente con el mismo `code` que la API.

```rust,ignore
// features/whoami.rs: como un handler, pero recibe el usuario y la entrada ya validados.
pub async fn tool<R: UserRepository>(
    use_cases: UseCases<R>,
    user: Arc<AppUser>,
    _input: NoInput,
) -> Result<AppUser, ApplicationError> {
    Ok(use_cases.me((*user).clone()))
}

// <módulo>/mcp.rs: compone las tools del módulo, como router.rs compone los handlers.
pub fn tools<R: UserRepository>(repository: R, signer: CursorSigner) -> Tools<AppUser> {
    Tools::new().tool(
        Tool::read_only(
            "whoami",
            "Devuelve el usuario autenticado en esta aplicación: id, email y nombre.",
            UseCases::new(repository, signer),
            features::whoami::tool::<R>,
        )
        .title("Quién soy"),
    )
}
```

`Tools::merge` une las de varios módulos. Al construir el servidor se comprueba cada tool: nombre `snake_case` de 1 a 64 caracteres, único; descripción no vacía; entrada con `additionalProperties: false`; salida de tipo objeto. Un fallo impide el arranque.

## Composición

```rust,ignore
// main
wx_api::run(Components::new().database().cursors().auth().mcp(), bootstrap::build_app)

// build_app(resources: Resources<Database, Cursors, Auth, Mcp>)
let auth = resources.auth_service(user_repository.clone()).await?;
let tools = users::mcp::tools(user_repository.clone(), signer.clone());
let mcp = resources
    .mcp(user_repository.clone(), tools)
    .await?
    .named(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
Ok(Application::new(router, openapi).with_mcp(mcp))
```

`.mcp()` solo puede declararse después de `.auth()`: reutiliza su emisor y su JWKS (una sola descarga y caché compartida), así que el mismo usuario de Better Auth es el mismo usuario local en la API y en MCP. `Resources::mcp` recibe el mismo resolver que `auth_service`. `McpServer::instructions` añade indicaciones generales para el modelo.

## Configuración

| Variable | Valor |
|---|---|
| `MCP_RESOURCE_URL` | Obligatoria con `.mcp()`. URL pública exacta del endpoint, en forma canónica: `https://<host>/mcp` (`http` solo en `localhost`/loopback), host en minúsculas, sin puerto predeterminado, barra final, usuario, query ni fragmento. Es la audiencia (`aud`) de los tokens y debe ser distinta de `AUTH_AUDIENCE` |
| `CORS_ALLOWED_ORIGINS` | Los mismos orígenes permiten llamar a `/mcp` desde un navegador. Sin definir, solo clientes que no son navegadores |

Requiere un verificador JWT (`auth-jwt`, `auth-better-auth-jwt` o `auth-cognito`). La feature `mcp` no lo activa por sí misma, para no cambiar los providers compilados.

Endpoints que añade:

| Ruta | Función |
|---|---|
| `POST /mcp` | JSON-RPC de MCP. Sin sesiones ni SSE: cada petición es independiente y recibe JSON, también en Lambda. Admite el protocolo 2026-07-28 (sin `initialize`, con `server/discover`) y los anteriores con `initialize` |
| `GET /.well-known/oauth-protected-resource/mcp` | Metadatos del recurso protegido (RFC 9728): `resource`, `authorization_servers` (el `AUTH_ISSUER`), `scopes_supported: ["mcp:read"]`. Públicos |
| `GET /.well-known/oauth-protected-resource` | Los mismos, para clientes que no añaden la ruta |

## Flujo de autorización

1. El cliente llama a `/mcp` sin token y recibe `401` con `WWW-Authenticate: Bearer resource_metadata="…/.well-known/oauth-protected-resource/mcp", scope="mcp:read"`.
2. Lee los metadatos, descubre el servidor de autorización (`AUTH_ISSUER`) y sus endpoints (RFC 8414).
3. Se identifica como cliente OAuth (Client ID Metadata Document o registro previo) y abre el navegador: el usuario inicia sesión y consiente.
4. Obtiene un access token con PKCE y `resource=<MCP_RESOURCE_URL>`: JWT `at+jwt` con `aud` igual al recurso, `scope` con `mcp:read` y `sub` del usuario.
5. Repite la llamada con `Authorization: Bearer <token>`. `wx_api` verifica el token, hidrata el usuario y ejecuta la tool.

Las respuestas de error de autorización son JSON con el formato común: `401 unauthorized` (con `error="invalid_token"` en el reto si había token), `403 insufficient_scope`, `403 forbidden` (sin usuario local), `403 host_not_allowed`, `403 origin_not_allowed` y `503` si el JWKS no está disponible.

## Servidor de autorización con Better Auth

Better Auth actúa como servidor OAuth 2.1 con `@better-auth/oauth-provider`. Esta configuración se ha probado de extremo a extremo con la versión 1.7.29: descubrimiento, registro, login, consentimiento, PKCE, token, `tools/call` y rechazos.

- Plugins `jwt()` y `oauthProvider()`, más `cimd()` (`@better-auth/cimd`, perfil `mcp-2026-07-28`) para que los clientes MCP se identifiquen con la URL de su documento de metadatos, sin registro dinámico abierto. En Node, `fetchClientMetadataResource` de `@better-auth/cimd/node` (incluye protección SSRF) e `isMetadataDocumentUrlAllowed` como lista de hosts permitidos.
- `jwt({ jwt: { issuer } })` explícito, igual a `AUTH_ISSUER`: así los JWT de sesión y los access tokens OAuth comparten emisor y JWKS, y el mismo `sub` es el mismo usuario local.
- `MCP_RESOURCE_URL` en `resources` del proveedor (sustituye a `validAudiences`, eliminado en 1.7) y en `clientRegistrationDefaultResources`. El access token solo es JWT si la petición lleva `resource` y el plugin `jwt` está activo; si no, es opaco y `wx_api` lo rechaza.
- Scope `mcp:read` en `scopes`, permitido para ese recurso.
- `customAccessTokenClaims` con `name` y `email` del usuario: el access token no los incluye por defecto y sin ellos una identidad nueva no puede darse de alta desde MCP (una ya vinculada sí funciona).
- `loginPage` y `consentPage`: páginas propias. Better Auth las abre con la petición de autorización firmada en la query (`sig`). La de login llama a `POST /sign-in/email` con `oauth_query` igual a esa query, y la de consentimiento a `POST /oauth2/consent` con `accept` y `oauth_query`. Ambas responden `{ redirect, url }` para continuar el flujo. Servirlas con `frame-ancestors 'none'` para evitar el *clickjacking* del consentimiento.
- `clientRegistrationDefaultApplicationType: "infer"` si se admite registro dinámico: los clientes MCP nativos con callback en loopback (`http://127.0.0.1:<puerto>`) no envían `application_type` y, con el valor por defecto (`web`), se rechazan.
- `grantTypes: ["authorization_code", "refresh_token"]`, sin `client_credentials`.
- Metadatos RFC 8414: los clientes los piden en `<origen del issuer>/.well-known/oauth-authorization-server` más la ruta del issuer, si la tiene (con issuer `https://auth.example.com/api/auth`, en `https://auth.example.com/.well-known/oauth-authorization-server/api/auth`). Esa ruta queda fuera del `basePath` del handler de Better Auth: montarla con `oauthProviderAuthServerMetadata`, y `/.well-known/openid-configuration` con `oauthProviderOpenIdConfigMetadata`.
- No activar `allowUnauthenticatedClientRegistration` fuera de local: cualquiera podría registrar clientes (aunque cada token siga exigiendo login y consentimiento).
- CORS sin credenciales y desde cualquier origen solo en los endpoints para clientes OAuth (`token`, `register`, `revoke`, JWKS y metadatos), por si el cliente MCP se ejecuta en un navegador.
- Las claves del plugin `jwt` determinan el algoritmo: con EdDSA (por defecto) sirve `AUTH_PROVIDER=better-auth-jwt`; con RS256, `AUTH_PROVIDER=jwt` y `AUTH_JWT_ALGORITHM=RS256`.

Con Cognito, los clientes deben registrarse previamente y las *resource indicators* dependen del plan de Managed Login; comprobar que el `aud` del access token es el recurso antes de usarlo.

## Pruebas

[`mcp::testing`](crate::mcp::testing) (features `mcp` y `test-util`) prueba las tools a través del servidor completo, sustituyendo solo la verificación del token: autorización, rmcp, validación y traducción de errores son las de producción.

```rust,ignore
let client = McpTestClient::authenticated(user, users::mcp::tools(repository, signer));
let output = client.call_tool("whoami", json!({})).await;
assert!(!output.is_error);
assert_eq!(output.content["id"], json!(user_id));
```

Por cada tool, probar el resultado con el usuario del token, que los argumentos no pueden elegir otro propietario (campo desconocido → `invalid_arguments`) y los errores de validación y de negocio. `McpTestClient::unlinked` y `testing::request` cubren los rechazos de autorización.

Para una prueba manual contra el emisor real, MCP Inspector (`npx @modelcontextprotocol/inspector`) con la URL de `MCP_RESOURCE_URL` sigue el flujo OAuth completo.

## Métricas

El núcleo registra `mcp.server.operation.duration` (histograma, segundos; convenciones semánticas de OpenTelemetry para MCP) por cada `tools/call` de una tool registrada, con `mcp.method.name="tools/call"`, `gen_ai.tool.name` y, si falla, `error.type` (`invalid_arguments`, `validation_error`, `not_found`, `forbidden`, `conflict`, `invalid_cursor`, `service_unavailable`, `internal_error`). Una tool desconocida no se registra: su nombre lo elige el cliente. Las peticiones a `/mcp` aparecen además en las métricas HTTP. Ver [`guides::metrics`](crate::guides::metrics).
