# Listados tipados y cursores firmados

## Decisiones

- Los repositorios eligen explícitamente los campos seleccionados, filtros y órdenes permitidos mediante tipos Rust concretos. Una columna nueva no queda expuesta por aparecer en el modelo o esquema.
- No existe un CRUD universal ni un constructor SQL basado en nombres recibidos del cliente. Cornucopia genera tipos desde consultas estáticas y parametrizadas. Los `match` exhaustivos permiten detectar órdenes sin implementar al compilar.
- La verificación SQL de Cornucopia se realiza durante la generación contra un esquema; Cargo no comprueba la versión de esquema de una base desplegada. Aplicar las migraciones correspondientes.
- `PaginationSpec` declara fila, orden, filtros, posición y un `RESOURCE` único. Define cómo extraer una posición y comprobar su correspondencia con el orden. Usuarios lo implementa en `src/modules/users/domain/repository/pagination.rs`.
- `PageQuery<Spec>` centraliza el protocolo: validar la continuación y su contexto, calcular el límite de consulta, recortar filas y construir la página y el siguiente cursor. Cada repositorio conserva la comparación y ordenación SQL específicas de sus campos y tipos.
- Los DTO HTTP mantienen explícitos los parámetros, normalización, validación con `validator` y documentación OpenAPI. Rechazar campos desconocidos y valores fuera de los enums permitidos.

## Contrato HTTP

```http
GET /users?limit=20&sort=last_name&direction=asc&first_name=ana
```

La respuesta contiene `items`, `next_cursor` y `has_more`. La petición siguiente conserva filtros y orden y añade `after=<next_cursor>`. Se permite cambiar `limit` (1–100; 20 por defecto). El orden predeterminado es `id desc`. No se usa OFFSET ni se calcula un total por defecto.

Usuarios permite ordenar por `id`, `first_name` o `last_name`; el ID desempata en el mismo sentido. Los filtros de nombre/apellido son contenido literal case-insensitive, con AND y trim exterior. Vacío significa ausencia de filtro; `%` y `_` son literales. La ordenación usa la collation de PostgreSQL, igual que los índices y la comparación keyset.

Productos reutiliza el mismo motor con órdenes `id` y `name`, y filtro opcional `name`. Su contexto de filtros incluye además `user_id`, obtenido del usuario autenticado y no expuesto como parámetro HTTP. Esta inclusión impide reutilizar un cursor de una cuenta en otra; el repositorio mantiene igualmente `WHERE user_id = ...` en cada consulta. La firma del cursor no sustituye esa restricción SQL.

No hay una instantánea entre peticiones: actualizar campos de ordenación puede desplazar registros. UUIDv7 no sustituye a una fecha de creación ni garantiza el orden de las transacciones.

## HMAC y configuración

La **clave HMAC** se genera una sola vez con OpenSSL (32 bytes aleatorios codificados en Base64):

```sh
openssl rand -base64 32
```

Guardar el resultado de forma segura y configurarlo antes de arrancar:

```sh
export CURSOR_HMAC_KEY='<resultado generado anteriormente>'
# Con DATABASE_URL y la configuración de autenticación definidos:
cargo run --features auth-better-auth-jwt
```

Los **tokens de cursor firmados** no se generan manualmente: la aplicación los devuelve en `next_cursor` cuando existen más resultados. Enviar ese valor como `after` en la siguiente petición. Ni la clave HMAC ni estos cursores sirven para iniciar sesión o generar JWT de Better Auth.

En un despliegue real, generar la clave una sola vez y guardarla en un gestor de secretos. Todas las réplicas deben recibir la misma clave persistente. No regenerarla en cada arranque, no registrarla en logs y no incluirla en Git. La aplicación falla al arrancar si falta o no representa exactamente 32 bytes en Base64 estándar. Los tests usan claves fijas únicamente en código de pruebas.

Formato: `v1.<payload-base64url>.<firma-base64url>`, sin padding. La firma HMAC-SHA256 incluye un prefijo de dominio/versión y el payload codificado. El algoritmo no se elige desde el token. El payload contiene versión, recurso, filtros normalizados, orden, dirección y posición; no contiene el tamaño de página.

Se limita la longitud antes de decodificar, se verifica la firma mediante la librería criptográfica y su comparación en tiempo constante **antes** de deserializar y se comprueba después el contexto tipado. Se rechazan tokens corruptos, sin firma, de otro recurso o incompatibles con la consulta. Los fallos de formato, firma o contexto devuelven un `400` genérico con `code: invalid_cursor`, sin diferenciar fallos criptográficos. Como el resto de restricciones declaradas en los DTO, un `after` vacío o de más de 4096 caracteres se rechaza antes mediante `validator` con `422 validation_error` sobre el campo `after`; el motor aplica además su propio límite de 4096 bytes antes de procesar el token.

HMAC garantiza integridad, **no confidencialidad**: el payload se puede leer. No introducir secretos en filtros o posiciones. Los tokens anteriores sin firma dejan de ser válidos. La rotación de clave invalida todos los cursores anteriores: esta versión no implementa múltiples claves ni caducidad temporal.

Un cursor no es una credencial. Si se añaden permisos o tenants, el repositorio debe aplicar siempre esas restricciones y el contexto de acceso debe quedar vinculado al cursor. Firmarlo no sustituye autorización, aislamiento de datos, rate limiting ni TLS.

## Añadir una entidad

1. Definir la fila, un enum de órdenes permitidos, un struct de filtros y una posición tipada.
2. Implementar `PaginationSpec` con un `RESOURCE` único y extracción/correspondencia de posición.
3. Definir el DTO HTTP con restricciones y OpenAPI; convertirlo por movimiento de datos en entrada del caso de uso independiente de HTTP. El caso de uso construye los filtros autorizados y `PageQuery` con el firmante proporcionado por bootstrap. Los errores de paginación son independientes del transporte y se traducen a HTTP en la frontera.
4. Consultar como máximo `query.fetch_limit()` filas con SQL parametrizado y un desempate único coherente con el cursor; no cargar el listado completo para paginar en memoria.
5. Dejar que `query.into_page(rows, signer)` construya la respuesta. No implementar codificación, HMAC ni comparación de contexto en la entidad.
6. Probar paginación, empates, filtros, ambos sentidos y rechazo de entrada con HTTP y PostgreSQL aislado. Comprobar también la documentación OpenAPI.

## Validación

```sh
cargo test
cargo clippy --all-targets -- -D warnings
TEST_DATABASE_URL='postgres://...' cargo test postgres_cursor -- --ignored
```

La última prueba requiere PostgreSQL 18 y permiso para crear un esquema temporal; no modifica las tablas existentes. Para generar Cornucopia desde el esquema sin alterar la base actual:

```sh
cornucopia fresh --url 'postgres://usuario:clave@host:5432' sql/schema/schema.sql
```
