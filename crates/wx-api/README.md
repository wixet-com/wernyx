# wx-api — Wixet API

Biblioteca interna reutilizable para backends Axum. El nombre del paquete Cargo es `wx-api`; en Rust se importa como `wx_api`. No depende de los módulos de una aplicación ni de sus consultas generadas por Cornucopia.

## Responsabilidades

- Configuración común y ejecución HTTP o Lambda mediante `run(build_app)`.
- Recursos de composición: pool PostgreSQL y firmante de cursores.
- Contratos de identidad, providers y extractores de usuario hidratado.
- Validación y errores HTTP, normalizadores de entrada y OpenAPI.
- Paginación keyset y cursores HMAC.

Cada aplicación aporta modelos, casos de uso, repositorios concretos, consultas, esquema de base de datos, autorización y resolver de usuarios locales. Su `build_app` recibe `Resources` y devuelve `Application<U>`; el `main` llama a:

```rust,ignore
wx_api::run(bootstrap::build_app).await
```

`resources.auth_service(resolver).await` construye el servicio de autenticación configurado con el resolver propio. `Application::new(router, openapi, auth)` recibe la composición; `into_router()` permite probarla sin abrir un listener.

## Features

Las features predeterminadas están vacías. Arrancar un servicio exige seleccionar un provider compilado y configurar `AUTH_PROVIDER`; no hay fallback anónimo.

| Feature | Función |
|---|---|
| `auth-better-auth-jwt` | Verificar JWT EdDSA/Ed25519 mediante JWKS |
| `runtime-lambda` | Ejecutar en Lambda en lugar de abrir un listener HTTP |
| `auth-aws-gateway` | Consumir contexto JWT verificado del gateway; activa `runtime-lambda`, sin incorporar el verificador JWT directo |

La aplicación de este workspace conserva esas features y las reenvía a la biblioteca. Para verificar un JWT directamente dentro de Lambda se combinan `runtime-lambda` y `auth-better-auth-jwt`.

## Configuración y validación

La documentación canónica de la biblioteca está dentro del paquete:

- [Configuración, features, TLS y arranque](docs/configuration.md).
- [Autenticación e identidad](docs/authentication.md).
- [Paginación y cursores HMAC](docs/pagination.md).
- [Estructura y composición de aplicaciones](docs/application-structure.md).
- [Ejemplo mínimo compilable](examples/minimal.rs).

Las mismas guías aparecen en rustdoc, bajo `wx_api::guides`, junto a los tipos y funciones públicos. `.env` no se carga automáticamente. TLS PostgreSQL solo se activa con `sslmode=require`; sin ese parámetro o con `disable`, no hay TLS.

```sh
cargo check -p wx-api --no-default-features
cargo test -p wx-api --all-features
cargo clippy -p wx-api --all-targets --all-features -- -D warnings
cargo doc -p wx-api --all-features --no-deps --open
cargo check -p wx-api --example minimal --features auth-better-auth-jwt
```

El ejemplo permite ver la composición sin copiar entidades de otra aplicación. Su resolver devuelve `None` deliberadamente; con identidad válida, `/me` devuelve `403` hasta aportar una resolución local real. OpenAPI declara `/me` y su seguridad; `/health` y `/health/ready` los aporta el core. No incluye almacenamiento ni aprovisionamiento de cuentas de producción.

## Distribución de la documentación

`docs/`, `README.md` y `examples/` se incluyen en el paquete Cargo. Rustdoc incorpora las guías mediante `include_str!`; no necesita los archivos del repositorio de una aplicación. La metadata de docs.rs habilita todas las features para documentar las interfaces disponibles.

Por ahora se utiliza mediante dependencia local; no se ha publicado en crates.io ni desplegado documentación en docs.rs. La documentación específica de cada aplicación debe enlazar estas guías sin mantener copias. No registrar credenciales, tokens, claves HMAC ni URLs de conexión completas.
