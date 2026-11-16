# Autenticación e identidad local

## Alcance y contratos

La base distingue entre presencia y ausencia de identidad autenticada; no implementa ACL, roles, permisos de negocio ni aislamiento de tenants. Esas políticas corresponden a cada aplicación.

El flujo es `AuthenticationProvider → AuthIdentity(issuer, subject, perfil opcional) → UserResolver → usuario local hidratado`. El identificador externo no sustituye al UUIDv7 de la entidad local y no se vinculan cuentas por email. El perfil opcional `AuthProfile` transporta solo `name` y `email`, normalizados y validados para un posible alta; nunca roles ni permisos.

- `AuthenticatedUser` exige `id() -> Uuid` y `email() -> &str`. Cada aplicación puede implementar el trait sobre su modelo completo. La interfaz no demuestra que el email esté verificado ni impone otros campos.
- `UserResolver` asocia su tipo `User` al modelo de la aplicación y resuelve la identidad externa. El resolver de usuarios crea una cuenta local en el primer acceso si no existe y recibe un perfil verificado completo y válido. No sincroniza automáticamente perfiles ya existentes.
- `AuthService<User>` encapsula provider y resolver, se inyecta mediante `Extension` y reutiliza el resultado dentro de la petición. No mantiene perfiles hidratados entre peticiones.
- `CurrentUser<User>` entrega un `Arc<User>` hidratado o rechaza la petición.
- `OptionalUser<User>` devuelve `None` únicamente si no hay credencial. Una credencial inválida, usuario sin vínculo o fallo de infraestructura no se convierte en anónimo.
- Un handler sin estos extractores es público y no ejecuta autenticación ni consulta de hidratación.

El handler protegido usa `CurrentUser<AppUser>` como extractor de identidad hidratada. Después pasa los datos de usuario al caso de uso, sin propagar el extractor ni errores HTTP a la operación. La hidratación del resolver se realiza antes de ejecutar el caso de uso.

Ver `src/modules/users/features/me.rs` como ejemplo de adaptación HTTP y `src/modules/users/application/use_cases.rs` para el método independiente del transporte que invoca. El resolver PostgreSQL se implementa en `src/modules/users/infrastructure/postgres_repository.rs`.

Las rutas protegidas son `GET /me`, `GET /products`, `POST /products`, `DELETE /products/{id}` y `GET /users/{id}/products`. **Los endpoints CRUD `/users` existentes siguen siendo públicos**: no se ha decidido una política de acceso para ellos. Antes de desplegar una aplicación real, declarar explícitamente qué rutas requieren `CurrentUser` y aplicar sus permisos de negocio. OpenAPI declara seguridad Bearer por operación, no globalmente.

Productos demuestra una política concreta de la aplicación, no una ACL impuesta por el núcleo: solo permite operar sobre filas con `user_id` igual al UUID local autenticado. El ID del propietario nunca procede del body/query; se incluye en todas las consultas SQL y en el contexto firmado del cursor. Un borrado ajeno devuelve `404`, igual que uno inexistente.

El listado anidado `GET /users/{id}/products` es un alias protegido del listado propio registrado con `Router::nest`. Su caso de uso exige que el ID del path corresponda al usuario autenticado, o devuelve un resultado que HTTP traduce a `404` sin consultar productos ajenos. Reutiliza el caso de uso del listado, DTO de query y contexto de cursor existentes; el propietario SQL sigue viniendo del usuario hidratado por `CurrentUser`. El nesting no añade permisos ni convierte las rutas públicas del padre en protegidas automáticamente.

## Errores y comportamiento cerrado

| Caso | Resultado |
|---|---|
| Sin identidad y `CurrentUser` | `401 unauthorized`, con `WWW-Authenticate: Bearer` |
| Sin identidad y `OptionalUser` | `None` |
| Credencial inválida | `401 unauthorized`, también con `OptionalUser` |
| Identidad válida sin vínculo local, con `name` y `email` válidos | Alta automática y usuario hidratado |
| Identidad válida sin vínculo local ni perfil suficiente | `403 forbidden` |
| Perfil completo con nombre o email inválidos | `401 unauthorized`, sin insertar datos |
| Error del resolver/base de datos | `500 internal_error` |
| Error al obtener claves necesarias durante una petición | `503 authentication_unavailable` |
| Falta la inyección de `AuthService` | `500`, error de configuración |

Los mensajes públicos no contienen tokens ni detalles criptográficos o de base de datos. No registrar credenciales, cookies ni JWT completos.

## Features y configuración

Por defecto no se compila ningún provider ni dependencias JWT. Un arranque real exige seleccionar un provider explícitamente mediante `AUTH_PROVIDER` y compilar su feature; no hay provider anónimo, claves por defecto ni fallback automático.

| Feature | Responsabilidad |
|---|---|
| `auth-better-auth-jwt` | Verificación Bearer exclusivamente EdDSA/Ed25519 de Better Auth mediante JWKS |
| `runtime-lambda` | Ejecución Lambda en lugar de listener HTTP |
| `auth-aws-gateway` | Contexto del authorizer HTTP API v2; activa también `runtime-lambda` |

Ejecución y autenticación son conceptos separados. Si se compilan varias features, `AUTH_PROVIDER` sigue eligiendo una sola implementación; no se prueban providers alternativos cuando falla una credencial. Con `runtime-lambda` el ejecutable utiliza el runtime Lambda, también en una compilación `--all-features`.

En todos los modos se requieren `DATABASE_URL` y `CURSOR_HMAC_KEY` (ver `pagination.md`). Las credenciales y secretos deben proceder del entorno o de un gestor de secretos, no de Git. No se carga un archivo `.env` automáticamente.

El servidor HTTP escucha en `0.0.0.0:3000` por defecto. Para cambiar el puerto:

```sh
PORT=4000 cargo run --features auth-better-auth-jwt
```

`PORT` admite enteros entre 1 y 65535. Si no está definido se usa 3000; si está vacío o es inválido, el arranque falla sin conectar a los servicios externos. En modo `runtime-lambda` no se abre un listener y `PORT` se ignora. El resto de variables obligatorias debe estar configurado igualmente.

### Better Auth local

```sh
export AUTH_PROVIDER=better-auth-jwt
export AUTH_ISSUER=http://localhost:3001
export AUTH_AUDIENCE=http://localhost:3001
export AUTH_JWKS_URL=http://localhost:3001/api/auth/jwks
export DATABASE_URL='postgres://usuario:clave@localhost:5432/base'
# Configurar CURSOR_HMAC_KEY de forma persistente, sin regenerarla en cada arranque.
cargo run --features auth-better-auth-jwt
```

El algoritmo del verificador directo es fijo: **EdDSA con Ed25519**, como el JWT predeterminado de Better Auth y el JWKS de Neon Auth usado en este proyecto. No hay selección de algoritmo por configuración. RS256, HS256, otras curvas y tokens sin firma no se aceptan.

Otros parámetros opcionales: `AUTH_JWKS_CACHE_SECONDS` (300 por defecto, rango 5–3600) y `AUTH_HTTP_TIMEOUT_SECONDS` (5 por defecto, rango 1–60 en esta configuración por segundos). Se validan al arrancar; no pueden desactivar límites de seguridad. La tolerancia temporal del JWT es de 30 segundos.

Better Auth sigue siendo un servicio externo: gestiona login, sesiones y emisión de tokens. El adaptador Rust verifica tokens del plugin JWT/JWKS, no cookies de sesión ni el JWT HS256 de la caché de sesión. El cliente obtiene el JWT del plugin y envía `Authorization: Bearer <token>`.

El plugin JWT de Better Auth usa EdDSA por defecto; el verificador de la API admite exclusivamente ese algoritmo con Ed25519. Configurar issuer y audience explícitos y el mismo `sub` estable en todos los entornos. El authorizer JWT nativo de AWS HTTP API sigue requiriendo algoritmos RSA: para usarlo, el emisor debe publicar claves y emitir tokens compatibles, como RS256. Esas claves las verifica AWS, no nuestro provider `aws-gateway`; quitar RSA del verificador directo no altera ese provider ni amplía las capacidades del gateway.

También se puede ejecutar el verificador dentro de Lambda compilando `runtime-lambda,auth-better-auth-jwt` y seleccionando `AUTH_PROVIDER=better-auth-jwt`. En ese modo el gateway no debe exigir su authorizer JWT RSA para esos tokens; la API verifica el Bearer por sí misma. No se añade soporte a authorizers Lambda personalizados ni se cambia el provider `aws-gateway`.

Usar tokens de corta duración; la firma y JWKS no comprueban si una sesión se revocó después de emitir el token. Un token puede seguir válido hasta su expiración, incluida la tolerancia de reloj configurada por el adaptador.

La URL JWKS se configura en el servidor, nunca se toma de `jku`, `x5u` ni otro campo del token. Se exige HTTPS salvo loopback/localhost para desarrollo. No se siguen redirecciones y se limitan tiempo, tamaño y número de claves. El provider valida firma, algoritmo fijo EdDSA, issuer, audience, expiración y claims temporales/identificador requeridos. Se usa una única verificación, sin intentar alternativas si falla. Solo se consideran claves OKP/Ed25519; `alg` en JWK, si está presente, debe ser EdDSA. Se aplican también `use` y `key_ops` cuando aparecen, y se rechazan identificadores duplicados entre claves aplicables. Las claves de otros tipos, incluidas RSA, no se incorporan a la caché.

El refresco de JWKS está acotado para evitar consultas ilimitadas provocadas por `kid` desconocidos. El arranque comprueba que existe un JWKS utilizable; una caída posterior no permite aceptar claves caducadas indefinidamente.

Los límites actuales son 16 KiB por token, 256 KiB por JWKS y 64 claves. EdDSA admite exclusivamente claves públicas OKP/Ed25519 con `x` en Base64 URL-safe canónico sin padding y 32 bytes decodificados; no Ed448 ni curvas arbitrarias. Los refrescos por `kid` desconocido y los reintentos después de un fallo tienen un cooldown de 30 segundos. Una clave nueva puede requerir esperar ese intervalo; planificar su publicación antes de emitir tokens que la usen. Las peticiones con claves conocidas y caché vigente no esperan al refresco de una clave desconocida; la caché expirada falla cerrada si no puede actualizarse.

No se descargan claves privadas ni se necesita `BETTER_AUTH_SECRET` en Rust. `CurrentUser` procede de nuestra base: el token solo inicializa una cuenta nueva; no sobrescribe el perfil de una cuenta local ya existente.

### AWS HTTP API → Lambda

```sh
export AUTH_PROVIDER=aws-gateway
export AUTH_ISSUER=https://auth.example.com
export AUTH_AWS_API_ID=abc123
export AUTH_AWS_ACCOUNT_ID=123456789012
cargo build --release --no-default-features --features auth-aws-gateway
```

El binario se empaqueta para el runtime personalizado de Lambda como `bootstrap`, con arquitectura y bibliotecas compatibles. Esta implementación no despliega recursos AWS ni configura IAM por sí sola.

El adaptador usa el contexto original de eventos HTTP API v2 preservado por `lambda_http`, concretamente `requestContext.authorizer.jwt.claims`. Comprueba API ID, cuenta e issuer esperados y obtiene `sub`. No decodifica JWT ni confía en `x-user-id`, `x-user-email`, cookies o cabeceras de identidad. No admite authorizers Lambda personalizados ni eventos REST API v1 como si fueran equivalentes.

En rutas públicas puede faltar authorizer. Si se solicita `OptionalUser` y llega un Bearer sin contexto verificado, no se lo convierte en identidad ni se lo degrada silenciosamente a anónimo. La mera presencia de un JSON con forma de evento AWS no acredita su procedencia.

**Responsabilidades obligatorias del despliegue:**

1. Configurar el authorizer JWT de HTTP API con issuer y audience correctos, JWKS/discovery accesible, RS256 y tokens destinados a esta API.
2. Asociarlo a todas las rutas que la aplicación protege con `CurrentUser`: `/me`, `GET /products`, `POST /products`, `DELETE /products/{id}` y `GET /users/{id}/products`. Las rutas públicas no lo exigen.
3. Restringir el permiso `lambda:InvokeFunction` concedido a `apigateway.amazonaws.com` al API/cuenta esperados mediante `SourceArn` y `SourceAccount` adecuados.
4. No habilitar Function URLs públicas ni conceder invocación directa a actores no confiables: podrían fabricar eventos con claims. Las comprobaciones de cuenta/API dentro del evento son defensa adicional, no una prueba criptográfica de procedencia.
5. No eliminar extensiones/contexto al adaptar la petición Lambda a Axum.
6. Configurar red y TLS para PostgreSQL según el despliegue. El pool usa TLS solo con `sslmode=require` en `DATABASE_URL`, verificando certificado y nombre del servidor; sin `sslmode` o con `disable` no hay TLS. No hay fallback a texto plano. La autenticación JWT no sustituye el cifrado de la conexión a la base ni completa el endurecimiento de infraestructura.

AWS puede mantener claves JWKS en caché hasta dos horas. Al rotar claves en Better Auth, conservar un período de coexistencia adecuado de claves antiguas y nuevas; la caché local no controla la caché del gateway.

No se ha verificado un despliegue real en AWS. Los tests convierten eventos HTTP API v2 mediante `lambda_http` y comprueban su consumo por el provider.

## Vínculo y ciclo de vida

La migración `003_users_auth_identity.sql` añade a `users` `email`, `auth_issuer` y `auth_subject`, una restricción única del par y comprobaciones de integridad. Las filas anteriores siguen sin vínculo; el CRUD público actual no permite asignar identidades.

Al resolver una identidad autenticada se busca primero por issuer/subject. Si ya existe, se devuelve el perfil local sin sobrescribirlo. Si no existe, se aprovisiona usando únicamente los claims `name` y `email` del JWT verificado o del contexto verificado de AWS. No se admiten valores de cabeceras de perfil del cliente.

El mapeo es `name → first_name`, `last_name = ''` y `email → email`. No se divide el nombre en palabras ni se copia el `sub` como UUID local. El nombre se normaliza con trim, debe tener entre 1 y 100 caracteres y no admitir controles; el email se normaliza con trim, debe ser válido y no superar 320 caracteres. Ambos providers aplican las mismas reglas mediante el DTO de perfil y `validator`, antes de invocar el resolver.

Si falta alguno de esos claims, no se crea una cuenta nueva y se mantiene `403`; las identidades previamente vinculadas pueden hidratarse sin aportar de nuevo el perfil. Un perfil completo pero inválido se rechaza en la entrada con `401`. El claim de email no tiene que incluir `email_verified`: la base no impone esa política y no afirma que un email firmado esté verificado.

La inserción usa SQL parametrizado y un upsert sobre la restricción única issuer/subject. Las altas concurrentes obtienen el mismo UUID y el perfil de la fila ganadora, sin sobrescribir sus nombres ni email. No se vincula una cuenta por coincidencia de email: otra identidad, incluso con el mismo correo, obtiene otra cuenta local.

El alta ocurre al consumir `CurrentUser` u `OptionalUser`, no al enviar un token a una ruta pública que no resuelve identidad. Otros resolvers de aplicaciones pueden implementar su propia política mediante el trait, sin modificar el núcleo.

La aplicación decide cómo sincroniza cambios de email, borra/desvincula usuarios y procesa bajas en Better Auth. Esta base no añade webhooks, roles ni ACL. **Eliminar una cuenta o vínculo local no revoca la identidad remota: un token válido con perfil suficiente puede volver a crear la cuenta.** Si se necesitan bloqueos o bajas definitivas, implementar esa política explícitamente antes de habilitar acceso. Cerrar la sesión remota tampoco revoca instantáneamente un JWT ya emitido.

Si se añaden ACL o tenants, aplicar las restricciones de negocio en cada operación y en SQL. Vincular también el contexto pertinente a los cursores; HMAC de paginación y autenticación son claves y responsabilidades separadas.

## Pruebas

```sh
cargo test
cargo test --features auth-aws-gateway
cargo test --features auth-better-auth-jwt
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
TEST_DATABASE_URL='postgres://...' cargo test postgres_cursor -- --ignored
```

El núcleo se prueba con providers/resolvers falsos sin credenciales reales. Los tests JWT usan claves Ed25519 exclusivamente de prueba y un servidor JWKS local, con pruebas negativas para otros algoritmos; no dependen de un servicio Better Auth desplegado. La integración PostgreSQL usa un esquema temporal para comprobar hidratación, unicidad y consultas parametrizadas, sin modificar las tablas existentes.

## Referencias verificadas

- [AWS HTTP API JWT authorizers](https://docs.aws.amazon.com/apigateway/latest/developerguide/http-api-jwt-authorizer.html)
- [Better Auth JWT/JWKS plugin](https://www.better-auth.com/docs/plugins/jwt)
- [Contexto preservado por lambda_http](https://docs.rs/lambda_http/latest/lambda_http/ext/extensions/trait.RequestExt.html)
