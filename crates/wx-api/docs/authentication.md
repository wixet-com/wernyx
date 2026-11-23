# Autenticación e identidad

## Contratos

```text
AuthenticationProvider → AuthIdentity → UserResolver → CurrentUser<User>
```

- `AuthenticatedUser` exige `id() -> Uuid` y `email() -> &str`, además de `Clone + Send + Sync + 'static`. No define roles, tenants ni correo verificado.
- `AuthIdentity` contiene issuer, subject y perfil opcional, y solo se construye con `AuthIdentity::new`, que valida issuer y subject (no vacíos, sin caracteres de control, hasta 2048 y 512 bytes). La identidad externa se enlaza por el par exacto issuer/subject, nunca por coincidencia de email. El identificador local no debe sustituirse por el subject.
- `UserResolver` pertenece a la aplicación: resuelve ese vínculo y decide el aprovisionamiento. Puede utilizar su propio repositorio y modelo de usuario; la biblioteca no conoce sus tablas.
- `AuthService<User>` va en el estado de los routers con rutas protegidas (`FromRef`; ver [`guides::components`](crate::guides::components)) y reutiliza la hidratación dentro de la petición, no entre peticiones.
- `CurrentUser<User>` exige identidad y usuario local. `OptionalUser<User>` solo devuelve `None` ante ausencia real de credenciales: errores e identidades sin vínculo no se degradan a anónimo.
- Un handler sin extractor de usuario no ejecuta autenticación ni hidratación; su política es pública dentro de la aplicación, sin perjuicio de restricciones externas del gateway.

La frontera HTTP proporciona al caso de uso una identidad confiable y datos de entrada validados; el caso de uso sigue siendo responsable de autorización y reglas de negocio, apoyándose en restricciones SQL y operaciones atómicas.

## Perfil opcional

Los providers solo propagan `name` y `email` desde JWT verificado o contexto autenticado del gateway. `AuthProfile::from_claims` (o `AuthProfile::new`) los normaliza con trim y valida antes de entregarlos al resolver; es la única forma de construir un perfil: nombre de 1–100 caracteres sin controles y email válido de hasta 320 caracteres. Si falta alguno, el perfil es `None`; un perfil completo inválido se rechaza.

El perfil no forma parte de la clave externa ni contiene roles o permisos. Un correo firmado no implica correo verificado. El resolver decide si puede crear una cuenta con ese perfil; no debe vincular por email, copiar privilegios ni sobrescribir automáticamente un perfil local existente. Un alta concurrente debe protegerse con integridad y atomicidad en su almacenamiento.

Eliminar un usuario local no revoca la identidad remota; si el resolver permite aprovisionamiento, un token aún válido podría recrearlo. Las bajas, bloqueos y sincronización son políticas de aplicación.

## Errores

| Caso | Resultado HTTP |
|---|---|
| Sin credencial y `CurrentUser` | `401 unauthorized`, con `WWW-Authenticate: Bearer` |
| Sin credencial y `OptionalUser` | Sin usuario |
| Credencial inválida, incluso con `OptionalUser` | `401 unauthorized` |
| Identidad válida sin usuario local resuelto | `403 forbidden` |
| Perfil completo inválido | `401 unauthorized` |
| Error del resolver | `500 internal_error`, o `503 service_unavailable` si PostgreSQL no está disponible |
| No se pueden actualizar las claves necesarias | `503 authentication_unavailable` |

No devolver detalles internos ni registrar tokens, cookies o cabeceras de credencial. Configuración y variables se describen en la guía `configuration` de este paquete.

## Verificador JWT: `jwt`, `better-auth-jwt` y `cognito`

Los tres providers son el mismo verificador ([`auth::providers::jwt::JwtProvider`](crate::auth::providers::jwt::JwtProvider)) con distinta configuración. Verifican `Authorization: Bearer` con las claves públicas de un JWKS.

**Un único algoritmo, fijado por configuración.** El token no lo elige: si su cabecera `alg` no coincide, se rechaza antes de buscar claves. No se prueban alternativas, y `none` y los algoritmos simétricos (HS*) no existen en este verificador.

| Algoritmo | Clave exigida en el JWKS | Emisores típicos |
|---|---|---|
| `EdDSA` | OKP/Ed25519, `x` de 32 bytes | Better Auth |
| `RS256` | RSA de 2048 a 8192 bits, exponente impar | Cognito, Auth0, Keycloak, Entra ID, Google |
| `ES256` | EC P-256, `x` e `y` de 32 bytes | Emisores con claves de curva elíptica |

**Claims.** Se validan la firma, `iss` exacto, la audiencia, `exp`, `nbf` cuando aparece, `sub` e `iat` (no futuro), con 30 segundos de tolerancia. La audiencia se comprueba en `aud` o, para emisores cuyos access tokens no lo llevan, en `client_id` ([`Audience`](crate::auth::providers::jwt::Audience)). Los claims esperados (como `token_use` en Cognito) deben tener exactamente su valor. Un claim de perfil con un tipo distinto de texto invalida el token.

**JWKS.**
- La URL es la configurada, nunca `jku`, `x5u` ni otros campos del token. Se exige HTTPS salvo loopback/localhost, sin credenciales, query ni redirecciones.
- Solo se usan las claves del tipo, curva y `alg` del algoritmo configurado, con `use` = `sig` y `key_ops` con `verify` cuando aparecen. Las demás se ignoran, porque un JWKS puede publicar claves de cifrado o para otros algoritmos.
- Una clave aplicable mal formada o débil, o dos con el mismo `kid`, invalidan el JWKS completo. Sin ninguna clave aplicable, el arranque falla.

**Límites y caché.** 16 KiB por token, 256 KiB por JWKS y 64 claves. Al construir el provider se descarga un JWKS utilizable o falla el arranque. La caché dura 300 segundos por defecto: la siguiente verificación que la necesite refresca tras caducar, sin tarea periódica. Un `kid` desconocido puede provocar un refresco anticipado con cooldown de 30 segundos. Los refrescos se coordinan entre peticiones, y los fallos y cancelaciones tienen backoff. La caché caducada no se utiliza si no puede actualizarse.

Planificar la publicación de claves nuevas antes de emitir tokens con ellas. JWKS no comprueba revocación de sesiones: un token puede seguir válido hasta su expiración. Usar tokens cortos cuando corresponda.

`cargo audit` puede señalar RUSTSEC-2023-0071 en el crate `rsa`, que `jsonwebtoken` incluye siempre. El aviso afecta a descifrar y firmar con una clave privada RSA; este verificador solo comprueba firmas con claves públicas.

### Better Auth (`better-auth-jwt`)

[`JwtConfig::better_auth`](crate::auth::providers::jwt::JwtConfig::better_auth): EdDSA/Ed25519, como el plugin JWT predeterminado de Better Auth, y audiencia en `aud`. No necesita claves privadas ni `BETTER_AUTH_SECRET`. El JWT del plugin y la cookie de sesión son credenciales diferentes; usar el JWT como Bearer. `iss`, `aud` y la ruta del JWKS no tienen por qué ser la misma URL: comprobar el contrato del emisor sin desactivar su validación.

El ejemplo `examples/better_auth.rs` del paquete incluye la configuración del plugin, las variables y la petición con el token.

### Amazon Cognito (`cognito`)

[`JwtConfig::cognito`](crate::auth::providers::jwt::JwtConfig::cognito) deriva todo del user pool (`<región>_<id>`): issuer `https://cognito-idp.<región>.amazonaws.com/<pool>`, JWKS `<issuer>/.well-known/jwks.json` y RS256. El tipo de token se elige explícitamente:

| `AUTH_COGNITO_TOKEN_USE` | Cliente comprobado en | `token_use` | Perfil para aprovisionar |
|---|---|---|---|
| `access` (recomendado por AWS para APIs) | `client_id` | `access` | Solo si un trigger *pre token generation* añade `name` y `email` |
| `id` | `aud` | `id` | `name` y `email` del usuario, si existen esos atributos |

Con access tokens sin perfil, una identidad ya vinculada se hidrata con normalidad, pero una nueva no puede aprovisionarse (`403`). El `sub` de Cognito es estable por usuario y pool. Los grupos (`cognito:groups`) y scopes no se propagan: la autorización de negocio es de la aplicación.

El ejemplo `examples/cognito.rs` del paquete crea con AWS CLI un user pool, un app client y un usuario de prueba, y muestra cómo obtener un ID o access token y la petición.

### Configuración propia (`jwt` o programática)

`AUTH_PROVIDER=jwt` admite cualquier emisor compatible indicando algoritmo, issuer, audiencia y JWKS. Para ajustes que no tienen variable (`Audience::ClientId`, claims esperados), construir el provider en `build_app` sin declarar `.auth()`:

```rust,no_run
# #[cfg(feature = "auth-jwt")]
# async fn example<R: wx_api::auth::UserResolver>(resolver: R) -> anyhow::Result<()> {
use wx_api::auth::{AuthService, providers::jwt::{Audience, JwtAlgorithm, JwtConfig, JwtProvider}};

let mut config = JwtConfig::new(
    JwtAlgorithm::Rs256,
    "https://issuer.example",
    Audience::ClientId("my-client".into()),
    "https://issuer.example/.well-known/jwks.json",
);
config.expected_claims = vec![("token_type".into(), "access".into())];
let auth = AuthService::new(JwtProvider::new(config).await?, resolver);
# let _ = auth;
# Ok(())
# }
```

`JwtProvider::new` devuelve [`wx_api::Error`](crate::Error): `Configuration` si la configuración no es válida (con [`ConfigError::setting`](crate::ConfigError::setting)) y `AuthenticationUnavailable` si el JWKS no responde o no tiene claves para el algoritmo. Con `?` en `build_app`, `run` conserva esa variante.

## Provider propio

Una aplicación con otra credencial (API keys, sesiones, mTLS en el gateway…) implementa [`AuthenticationProvider`](crate::auth::AuthenticationProvider) y construye el servicio en `build_app`, sin declarar `.auth()`. Así `AUTH_PROVIDER` no se lee y el provider puede usar recursos de la aplicación, como el pool. Sus errores de configuración siguen deteniendo el arranque antes de servir.

```rust
use wx_api::axum::http::request::Parts;
use wx_api::{
    auth::{AuthIdentity, AuthenticationProvider, bearer_token},
    http::ApiError,
};

const ISSUER: &str = "urn:example:api-keys";

struct ApiKeyProvider {
    // Por ejemplo, el pool para buscar las claves con SQL parametrizado.
}

impl ApiKeyProvider {
    async fn subject_for(&self, _key: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }
}

impl AuthenticationProvider for ApiKeyProvider {
    async fn authenticate(&self, parts: &Parts) -> Result<Option<AuthIdentity>, ApiError> {
        // Mismo parseo estricto que los providers incluidos: sin cabecera → anónimo.
        let Some(key) = bearer_token(parts)? else {
            return Ok(None);
        };
        let subject = self
            .subject_for(key)
            .await
            .map_err(|_| ApiError::AuthenticationUnavailable)?
            .ok_or(ApiError::Unauthorized)?;
        AuthIdentity::new(ISSUER, subject, None)
            .map(Some)
            .map_err(|_| ApiError::Unauthorized)
    }
}
```

Reglas para un provider propio, las mismas que cumplen los incluidos:
- Devolver `Ok(None)` solo ante ausencia real de credencial. Una credencial presente pero inválida es `Unauthorized`, y un fallo de una dependencia es `AuthenticationUnavailable`.
- Construir la identidad con `AuthIdentity::new` y el perfil con `AuthProfile::from_claims`, solo con datos verificados.
- Un issuer propio y estable por fuente de identidad: el enlace es el par issuer/subject.
- No registrar la credencial ni incluirla en errores.

## AWS HTTP API v2 y Lambda

El provider `aws-gateway` consume `requestContext.authorizer.jwt.claims` preservado por `lambda_http`. Comprueba API ID, cuenta e issuer esperados y obtiene subject/perfil. No decodifica JWT ni confía en `x-user-id`, cabeceras de perfil o un evento JSON de origen no acreditado. No consume authorizers Lambda personalizados ni eventos REST API v1.

El authorizer JWT nativo de HTTP API requiere algoritmos RSA. Sus claves las verifica AWS, no este provider. La alternativa es verificar dentro de Lambda con el verificador JWT: `runtime-lambda,auth-better-auth-jwt` para tokens EdDSA, sin exigir un authorizer JWT nativo incompatible, o `runtime-lambda,auth-cognito` para Cognito sin authorizer.

Obligaciones del despliegue:

1. Configurar issuer/audience y claves compatibles en el authorizer y asignarlo a las operaciones protegidas correspondientes.
2. Restringir `lambda:InvokeFunction` al API/cuenta permitidos mediante IAM, `SourceArn` y `SourceAccount`. Las comprobaciones de campos del evento no prueban su procedencia.
3. No habilitar acceso directo o Function URLs públicas que permitan fabricar eventos con claims.
4. Preservar el contexto del gateway al adaptar el evento a Axum.
5. Configurar red, TLS PostgreSQL y secretos independientemente de JWT.

AWS puede mantener claves JWKS en caché hasta dos horas; prever coexistencia de claves al rotar. Las pruebas locales de conversión de eventos no validan un despliegue real ni sus permisos IAM.
