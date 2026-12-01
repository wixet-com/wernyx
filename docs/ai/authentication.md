# Autenticación de esta aplicación

## Referencias canónicas del core

Los contratos de identidad, extractores, providers, caché JWKS y seguridad de AWS se documentan en la [guía de autenticación de wx-api](../../crates/wx-api/docs/authentication.md). Las variables y features están en su [guía de configuración](../../crates/wx-api/docs/configuration.md). Ambas viajan con el crate y aparecen en rustdoc; no duplicar aquí sus implementaciones o contratos genéricos.

Esta nota describe exclusivamente el resolver y las rutas de este backend.

## Composición y rutas

`main` declara `.auth()` en `Components`. `bootstrap::build_app` construye `PostgresUserRepository`, lo proporciona a `resources.auth_service(...)` y pasa el `AuthService<AppUser>` resultante a los routers de usuarios y productos, que lo guardan en su estado (`UsersState`, `ProductsState`) con `impl FromRef`. El resolver está en `src/modules/users/infrastructure/postgres_repository.rs`; implementa el contrato de `wx_api::auth::UserResolver` usando el modelo local `AppUser` de `users/domain/model.rs`.

- `GET /me`: protegido; devuelve el usuario local hidratado.
- `DELETE /me`: protegido; baja de la cuenta autenticada y de todos sus productos en una sola sentencia atómica. El UUID sale del usuario hidratado. Devuelve `404` si una baja concurrente ya la eliminó.
- `GET /products`, `POST /products`, `DELETE /products/{id}`: protegidos y limitados al propietario autenticado.
- `GET /users/{id}/products`: alias protegido del listado propio. El caso de uso exige que el padre coincida con el usuario autenticado o devuelve un resultado traducido a `404`. Reutiliza el caso de uso del listado y su contexto de cursor.
- Los CRUD `/users` existentes siguen siendo demostraciones públicas; no representan una política de gestión de cuentas para producción.

Los handlers convierten identidad/DTO en datos del caso de uso; no pasan `CurrentUser` ni `ApiError` a la aplicación. El propietario SQL viene siempre del UUID local hidratado, nunca del body/query. Un producto ajeno o inexistente devuelve el mismo `404`. El núcleo no impone esta autorización: la implementa el módulo de productos.

## MCP

`main` declara `.mcp()` después de `.auth()` y `build_app` pasa a `resources.mcp(...)` el mismo `PostgresUserRepository` como resolver, con las tools de `users::mcp::tools`. El servidor se monta con `Application::with_mcp`. Toda la autorización (reto OAuth, audiencia `MCP_RESOURCE_URL`, scope `mcp:read`, `Host`/`Origin`, usuario local) la hace `wx_api`; ver [`wx_api::guides::mcp`](../../crates/wx-api/docs/mcp.md).

- Tool `whoami` (`users/features/whoami.rs`): llama a `UseCases::me` con el usuario del token, como `GET /me`. Sin argumentos.
- Fase 2 prevista: `search_products` y `get_product`, limitadas al propietario con el mismo SQL que la API.
- Better Auth debe actuar además como servidor OAuth (`oauthProvider`, `jwt` con `issuer` igual a `AUTH_ISSUER`, `cimd`, `MCP_RESOURCE_URL` en `resources`, scope `mcp:read` y `name`/`email` en el access token para el alta). La receta está en la guía del core.
- Las pruebas de `users/features/mod.rs` usan `wx_api::mcp::testing::McpTestClient` con el repositorio simulado.

## Resolver, alta y ciclo de vida

El esquema define email, issuer/subject y su restricción única. Las filas sin issuer/subject quedan sin vínculo y el CRUD público no permite asignar identidades externas.

El resolver busca por el par exacto issuer/subject. Si existe, hidrata sin sobrescribir el perfil. Si no existe y la identidad verificada aporta un perfil completo válido, crea el usuario local: `name → first_name`, `last_name = ''`, email normalizado y UUIDv7 generado por PostgreSQL. No enlaza por email ni copia roles. La validación del perfil se realiza en el provider del core, no se repite en persistencia. Con `AUTH_PROVIDER=cognito` y access tokens, Cognito no envía `name` ni `email` salvo que un trigger *pre token generation* los añada: sin ellos, las cuentas ya vinculadas funcionan, pero las nuevas reciben `403`.

La inserción parametrizada y el upsert sobre issuer/subject hacen el alta atómica: accesos concurrentes obtienen el UUID ganador sin sobrescribir sus nombres o email. Una identidad nueva sin perfil suficiente no se aprovisiona; una ya enlazada puede hidratarse sin volver a aportar perfil.

Eliminar el usuario local no revoca su identidad externa. Un token válido con perfil suficiente podría recrearlo como una cuenta nueva y vacía; la aplicación debe definir bloqueo, baja definitiva o sincronización si los necesita. Sin perfil en el token, tras la baja la identidad queda sin usuario local (`403`). La FK de productos usa `ON DELETE RESTRICT` para impedir borrados en cascada desde el CRUD público: `DELETE /users/{id}` responde `409 user_has_products` si el usuario tiene productos, y solo `DELETE /me` borra la cuenta con sus productos. Cada alta automática incrementa la métrica `users.provisioned`; la sentencia que pierde una carrera de alta no cuenta (`inserted = false`).

## Despliegue y pruebas específicas

En Lambda, la API verifica el token con el mismo provider que en local (`runtime-lambda,auth-better-auth-jwt`); API Gateway no lleva authorizer JWT y la protección de las operaciones enumeradas arriba la aplica `CurrentUser`. Cumplir las obligaciones de despliegue de la guía del core (IAM, salida al JWKS, límite de peticiones). No se ha verificado un despliegue real en AWS.

```sh
cargo test --all-features
TEST_DATABASE_URL='postgres://...' cargo test postgres_cursor -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test postgres_products -- --ignored
```

Las pruebas PostgreSQL de módulos crean esquemas aislados y requieren PostgreSQL 18 con permiso `CREATE SCHEMA`. No usar la base de producción. Los tests de arranque comprueban configuración y selección de provider; las pruebas JWT pertenecen al crate `wx-api`.
