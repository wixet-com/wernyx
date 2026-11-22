# Paginación de usuarios y productos

El contrato del motor, los tokens HMAC, los límites y la integración genérica se documentan en la [guía de paginación de wx-api](../../crates/wx-api/docs/pagination.md). La [configuración común](../../crates/wx-api/docs/configuration.md) define `CURSOR_HMAC_KEY`. Estas guías son la fuente canónica y viajan con el crate.

## Contratos específicos

Ambos módulos usan límite 20 por defecto (1–100), orden predeterminado `id desc`, ID como desempate en el mismo sentido y `PageQuery` compartido. La respuesta es `items`, `next_cursor` y `has_more`, sin COUNT total ni OFFSET.

| Recurso | Órdenes permitidos | Filtros |
|---|---|---|
| Usuarios | `id`, `first_name`, `last_name` | `first_name` y `last_name` (3–100 caracteres), AND entre campos |
| Productos | `id`, `name` | `name` y propietario interno obtenido del usuario autenticado |

Las especificaciones están en `src/modules/<recurso>/domain/repository/pagination.rs`. Los filtros de texto usan contenido literal case-insensitive con trim exterior y vacío como ausencia: `%` y `_` no son comodines. La comparación keyset, orden e índices usan la misma collation PostgreSQL.

Los usuarios aprovisionados pueden tener apellido vacío; las posiciones de orden por apellido deben admitirlo. UUIDv7 no sustituye a `created_at` ni garantiza un orden global de transacciones.

El propietario de productos forma parte del contexto firmado y de cada consulta SQL, sin ser un parámetro HTTP. El alias `/users/{id}/products` autoriza al padre en el caso de uso y comparte contexto efectivo con `/products`: pueden intercambiar cursores para la misma cuenta, filtros y orden. No crear otro formato de cursor para el alias.

## SQL y validación

Las consultas concretas están en `sql/queries/`; se seleccionan mediante enums y matches cerrados, nunca columnas o SQL interpolados desde entrada. Cada consulta `list_*` sigue una de las dos plantillas de la guía, según la tabla [Qué solución usar](../../crates/wx-api/docs/pagination.md#qué-solución-usar):

| Recurso | Plantilla | Motivo |
|---|---|---|
| Productos | [Planes estables](../../crates/wx-api/docs/pagination.md#sql-con-planes-estables), `strpos` dentro de la CTE | El filtro está acotado al propietario por el índice `(user_id, ...)` |
| Usuarios | [Búsqueda híbrida](../../crates/wx-api/docs/pagination.md#plantilla-de-búsqueda-híbrida) con `pg_trgm` | Tabla global: un término raro recorrería la tabla entera |

El respaldo de usuarios usa `users_search_trgm_idx`, un índice de trigramas sobre `first_name || ' ' || last_name`; la extensión `pg_trgm` se declara en `schema.sql`. El adaptador construye los patrones con `wx_api::database::contains_pattern` y pasa `wx_api::pagination::SEARCH_SCAN_BUDGET`. Cornucopia valida contra el esquema durante la generación; Cargo no comprueba que una base desplegada tenga el esquema actual. No editar el código generado manualmente.

```sh
TEST_DATABASE_URL='postgres://...' cargo test postgres_cursor -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test postgres_products -- --ignored
TEST_DATABASE_URL='postgres://...' cargo test postgres_list_query_plans -- --ignored
```

`postgres_list_query_plans` recorre **todas** las consultas `--! list_*` de `sql/queries/` y comprueba su plan genérico con volumen y estadísticas, aplicando las reglas de la plantilla que corresponda (reconoce la híbrida por `:scan_budget`). Falla si una consulta nueva no sigue su plantilla, si a un orden le falta su índice o si falta el de trigramas; no hace falta registrarla en la prueba.

`postgres_cursor` inserta más filas que el presupuesto delante de unas pocas coincidencias, para que el respaldo de trigramas se ejecute, y compara todas las variantes y páginas con una consulta de referencia. Las pruebas necesitan permiso para crear la extensión `pg_trgm` en la base (es una extensión de confianza desde PostgreSQL 13).

Usar PostgreSQL 18 con permiso para esquemas temporales; las pruebas comprueban órdenes, empates, filtros y aislamiento de propietarios. Los índices de cada orden se declaran en `sql/schema/schema.sql`; regenerar Cornucopia y aplicarlos según [Esquema de base de datos](database-schema.md). La verificación criptográfica y construcción de páginas permanecen en el crate, no se duplican en estos módulos.
