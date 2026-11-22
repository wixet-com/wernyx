# Autenticación e identidad

## Contratos

```text
AuthenticationProvider → AuthIdentity → UserResolver → CurrentUser<User>
```

- `AuthenticatedUser` exige `id() -> Uuid` y `email() -> &str`, además de `Clone + Send + Sync + 'static`. No define roles, tenants ni correo verificado.
- `AuthIdentity` contiene issuer, subject y perfil opcional. La identidad externa se enlaza por el par exacto issuer/subject, nunca por coincidencia de email. El identificador local no debe sustituirse por el subject.
- `UserResolver` pertenece a la aplicación: resuelve ese vínculo y decide el aprovisionamiento. Puede utilizar su propio repositorio y modelo de usuario; la biblioteca no conoce sus tablas.
- `AuthService<User>` se instala como extensión y reutiliza la hidratación dentro de la petición, no entre peticiones.
- `CurrentUser<User>` exige identidad y usuario local. `OptionalUser<User>` solo devuelve `None` ante ausencia real de credenciales: errores e identidades sin vínculo no se degradan a anónimo.
- Un handler sin extractor de usuario no ejecuta autenticación ni hidratación; su política es pública dentro de la aplicación, sin perjuicio de restricciones externas del gateway.

La frontera HTTP proporciona al caso de uso una identidad confiable y datos de entrada validados; el caso de uso sigue siendo responsable de autorización y reglas de negocio, apoyándose en restricciones SQL y operaciones atómicas.

## Perfil opcional

Los providers solo propagan `name` y `email` desde JWT verificado o contexto autenticado del gateway. Los normalizan con trim y validan antes de entregarlos al resolver: nombre de 1–100 caracteres sin controles y email válido de hasta 320 caracteres. Si falta alguno, el perfil es `None`; un perfil completo inválido se rechaza.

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
| Error del resolver o falta de `AuthService` | `500 internal_error` |
| No se pueden actualizar las claves necesarias | `503 authentication_unavailable` |

No devolver detalles internos ni registrar tokens, cookies o cabeceras de credencial. Configuración y variables se describen en la guía `configuration` de este paquete.

## Better Auth y JWKS

El provider directo admite exclusivamente JWT **EdDSA con Ed25519**, como el plugin JWT predeterminado de Better Auth. Rechaza otros algoritmos antes de buscar claves; no prueba alternativas ni acepta tokens sin verificar. Valida firma, issuer, audience, expiración, `nbf` cuando aparece y claims requeridos `iss`, `aud`, `sub`, `iat`, `exp`; aplica una tolerancia temporal de 30 segundos y rechaza identificadores inválidos o emisión futura fuera de esa tolerancia.

El JWKS viene de una URL configurada, nunca de `jku`, `x5u` u otros campos del token. Se exige HTTPS salvo loopback/localhost, sin redirecciones. Solo se consideran claves públicas OKP/Ed25519 con `x` canónico Base64 URL-safe sin padding de 32 bytes. Si `alg` aparece debe ser EdDSA; `use` y `key_ops` deben admitir firma y verificación cuando aparecen. Se rechazan claves aplicables malformadas y `kid` duplicados. RSA, Ed448 y otras curvas no se admiten para la verificación directa.

Límites: 16 KiB por token, 256 KiB por JWKS y 64 claves. Al construir el provider se descarga un JWKS utilizable o falla el arranque. La caché dura 300 segundos por defecto: la siguiente verificación que la necesite refresca tras caducar, sin tarea periódica. Un `kid` desconocido puede provocar refresco anticipado con cooldown de 30 segundos. Los refrescos se coordinan entre peticiones, y los fallos/cancelaciones tienen backoff. La caché caducada no se utiliza si no puede actualizarse.

Planificar la publicación de claves nuevas antes de emitir tokens con ellas. JWKS no comprueba revocación de sesiones: un token puede seguir válido hasta su expiración. Usar tokens cortos cuando corresponda.

## AWS HTTP API v2 y Lambda

El provider `aws-gateway` consume `requestContext.authorizer.jwt.claims` preservado por `lambda_http`. Comprueba API ID, cuenta e issuer esperados y obtiene subject/perfil. No decodifica JWT ni confía en `x-user-id`, cabeceras de perfil o un evento JSON de origen no acreditado. No consume authorizers Lambda personalizados ni eventos REST API v1.

El authorizer JWT nativo de HTTP API requiere algoritmos RSA. Sus claves las verifica AWS, no este provider. Para tokens EdDSA, una alternativa es ejecutar el verificador directo dentro de Lambda con `runtime-lambda,auth-better-auth-jwt`, sin exigir un authorizer JWT nativo incompatible.

Obligaciones del despliegue:

1. Configurar issuer/audience y claves compatibles en el authorizer y asignarlo a las operaciones protegidas correspondientes.
2. Restringir `lambda:InvokeFunction` al API/cuenta permitidos mediante IAM, `SourceArn` y `SourceAccount`. Las comprobaciones de campos del evento no prueban su procedencia.
3. No habilitar acceso directo o Function URLs públicas que permitan fabricar eventos con claims.
4. Preservar el contexto del gateway al adaptar el evento a Axum.
5. Configurar red, TLS PostgreSQL y secretos independientemente de JWT.

AWS puede mantener claves JWKS en caché hasta dos horas; prever coexistencia de claves al rotar. Las pruebas locales de conversión de eventos no validan un despliegue real ni sus permisos IAM.
