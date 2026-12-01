# Paginación keyset y cursores firmados

## Contrato

El core implementa continuación hacia delante, sin OFFSET ni COUNT total. La integración HTTP declara `limit` (20 por defecto, 1–100), `after`, un enum cerrado de campos `sort` y `direction` (`asc`/`desc`). La aplicación elige filtros, campos y orden predeterminado; los ejemplos de esta base utilizan `id desc`.

La respuesta `CursorPage<T>` contiene `items`, `next_cursor` y `has_more`. Conservar filtros y orden al enviar `after`; se permite cambiar `limit`. Consultar `limit + 1` filas y devolver como máximo `limit`; el cursor se construye desde la última fila devuelta, no desde la adicional. Al terminar, `next_cursor` es `null`.

El orden necesita un desempate único y estable, normalmente el ID en el mismo sentido. La comparación de continuación, ORDER BY, collation e índices deben coincidir. No hay instantánea entre peticiones: modificar campos de ordenación puede mover filas. UUIDv7 no sustituye una fecha de creación ni garantiza orden global de transacciones.

## Tipos y responsabilidades

- Cada repositorio define structs/enums concretos para filtros, orden y posición y una implementación de `PaginationSpec` con un `RESOURCE` único. No exponer automáticamente columnas nuevas ni aceptar nombres SQL libres del cliente.
- `PageQuery<Spec>` verifica el cursor y su contexto, calcula `fetch_limit()`, recorta resultados y firma la continuación con `into_page(rows, signer)`.
- El caso de uso construye los filtros autorizados y orquesta la consulta. El repositorio ejecuta SQL parametrizado y aplica sus restricciones de acceso en todas las páginas.
- Los DTO HTTP declaran deserialización, normalización, validación y OpenAPI. No duplicar estos controles en el caso de uso ni crear formatos de cursor por entidad.
- `PaginationError` es independiente de HTTP. `ApplicationError` y su conversión a `ApiError` permiten conservar el sobre de errores común sin introducir Axum en casos de uso.

Los filtros y la semántica de búsquedas pertenecen a cada aplicación. Si admite filtros literales sin distinguir mayúsculas, debe implementarlos como tales en SQL y probar `%`, `_`, Unicode y la collation pertinente; la firma no define esa semántica.

## SQL con planes estables

Las sentencias preparadas pueden ejecutarse con un **plan genérico**, calculado sin conocer los valores de los parámetros. PostgreSQL lo elige por coste tras varias ejecuciones; no conviene depender de que no lo haga. Una condición que mezcla un parámetro con columnas, como `NOT $has_after OR (campo, id) > ($valor, $id)`, no puede usarse como condición de índice en ese plan: cada página recorre y descarta todas las anteriores, como un OFFSET. Medido con 300 000 filas: 0,6 ms con plan específico frente a 282 ms con plan genérico en una página profunda.

Escribir cada combinación de campo y sentido con dos ramas excluyentes, condicionadas solo por el parámetro, y los filtros una sola vez:

```sql
WITH filtered AS NOT MATERIALIZED (
    SELECT id, name FROM items
    WHERE owner_id = :owner_id
      AND strpos(lower(name), lower(:filter_name::text)) > 0
)
SELECT id, name FROM (
    (SELECT * FROM filtered
     WHERE :has_after::boolean AND (name, id) > (:after_name::text, :after_id::uuid)
     ORDER BY name ASC, id ASC LIMIT :page_limit::bigint)
    UNION ALL
    (SELECT * FROM filtered
     WHERE NOT :has_after::boolean
     ORDER BY name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY name ASC, id ASC;
```

- Una condición que solo depende de parámetros se evalúa una vez (`One-Time Filter`): la rama que no corresponde no se ejecuta. En la otra, la posición llega al índice como `Index Cond` también con plan genérico.
- `NOT MATERIALIZED` es obligatorio: sin él, una CTE usada dos veces se materializa y pierde el índice.
- El `ORDER BY` exterior garantiza el orden del resultado; PostgreSQL lo resuelve con `Merge Append` sobre las dos ramas ya ordenadas, sin ordenar filas.
- Poner primero la rama con cursor mantiene el orden de los parámetros (filtros, `has_after`, posición, límite).
- Cada campo de orden necesita dos consultas (`asc` y `desc`) y un índice `(ámbito..., campo, id)`. Los filtros no multiplican consultas: van dentro de la CTE, con vacío como ausencia. No usar SQL dinámico ni `ORDER BY CASE`, que impide usar el índice.
- Este patrón no necesita ajustes de sesión como `plan_cache_mode`.

### Filtros e índices

- **Igualdad, enum o rango**: incluir el campo en el índice delante del orden, `(ámbito, filtro, campo, id)`, y usar esta plantilla.
- **Texto («contiene», «empieza por»)**: elegir con la tabla de la sección siguiente.

Comprobar los planes con `EXPLAIN (GENERIC_PLAN)` contra una base con volumen y estadísticas (`ANALYZE`): la posición del cursor debe aparecer en `Index Cond` y no debe haber nodos `Sort` ni recorridos secuenciales.

## Búsqueda por texto

### Por qué el índice normal no basta

Un índice B-tree guarda los valores ordenados, como un diccionario: encuentra rápido una igualdad, un prefijo (`LIKE 'An%'`) o un rango. Una subcadena («contiene "ana"») puede estar en «Ana», «Mariana» o «Banana», repartidas por todo el índice, así que el B-tree no puede saltar a ellas. Para eso existe el índice de **trigramas** (`pg_trgm`, módulo oficial incluido en PostgreSQL y disponible en los servicios gestionados habituales): trocea cada texto en grupos de tres caracteres y encuentra las filas que contienen los trozos buscados.

Ninguno de los dos índices sirve solo para buscar **y** paginar en orden. Medido con un millón de filas y plan genérico:

| Término | Coincidencias | Índice ordenado + filtro | Solo trigramas | Híbrido |
|---|---|---|---|---|
| frecuente | 500 000 | 0,5 ms | 700–870 ms | 1–1,5 ms |
| medio | 10 000 | 8 ms | 27–30 ms | 3–11 ms |
| raro | 20 | 500–1 300 ms | 0,8 ms | 17–28 ms |
| inexistente | 0 | — | 0,6 ms | 1–24 ms |

- Recorrer el índice ordenado y descartar las filas que no coinciden cuesta en proporción a las filas descartadas: instantáneo si el término es frecuente, lentísimo si es raro.
- Los trigramas cuestan en proporción al número de coincidencias, que además hay que ordenar: instantáneo si el término es raro, lento si es frecuente.
- PostgreSQL no puede elegir entre ambos con un plan genérico, porque no conoce el término. Con planes específicos también se equivoca cuando los datos están correlacionados. Contar antes las coincidencias para decidir cuesta 120 ms con un término frecuente.

### Qué solución usar

Aplicar la primera fila que encaje:

| Caso | Solución |
|---|---|
| El listado está acotado por un ámbito indexado (propietario, tenant, padre) | Plantilla estable con `strpos(lower(campo), lower(:filtro)) > 0` dentro de la CTE: recorre como mucho las filas del ámbito |
| Tabla global, «empieza por» | B-tree con `text_pattern_ops` y plantilla estable |
| Tabla global, «contiene» | **Plantilla de búsqueda híbrida** con `pg_trgm` |
| Palabras con raíces, relevancia, tolerancia a erratas o acentos | Detenerse y acordar (búsqueda de texto completo, `unaccent` o un motor externo) |

### Plantilla de búsqueda híbrida

Una sola sentencia por campo de orden y sentido:

1. `scanned` recorre el índice ordenado desde el cursor con un **presupuesto** de filas ([`SEARCH_SCAN_BUDGET`](crate::pagination::SEARCH_SCAN_BUDGET), 10 000).
2. `fast` filtra ese recorrido y se detiene en cuanto llena la página. Es el caso habitual.
3. `decision` activa el respaldo solo si `fast` no llenó la página **y** el recorrido agotó el presupuesto. Si llegó al final de la tabla, `fast` ya es el resultado completo.
4. `matches` obtiene las coincidencias con el índice de trigramas y la rama final las ordena desde el cursor. Solo se ejecuta con el respaldo, que solo ocurre cuando hay pocas coincidencias: el peor caso ronda los 25 ms con un millón de filas.

```sql
WITH scanned AS NOT MATERIALIZED (
    SELECT * FROM (
        (SELECT id, first_name, last_name FROM users
         WHERE :has_after::boolean AND (first_name, id) > (:after_value::text, :after_id::uuid)
         ORDER BY first_name ASC, id ASC LIMIT :scan_budget::bigint)
        UNION ALL
        (SELECT id, first_name, last_name FROM users
         WHERE NOT :has_after::boolean
         ORDER BY first_name ASC, id ASC LIMIT :scan_budget::bigint)
    ) s
),
fast AS MATERIALIZED (
    SELECT * FROM scanned
    WHERE first_name ILIKE :first_name_pattern::text AND last_name ILIKE :last_name_pattern::text
    ORDER BY first_name ASC, id ASC LIMIT :page_limit::bigint
),
decision AS MATERIALIZED (
    SELECT (SELECT count(*) FROM fast) < :page_limit::bigint
       AND (SELECT count(*) FROM scanned) = :scan_budget::bigint AS fallback
),
matches AS MATERIALIZED (
    SELECT id, first_name, last_name FROM users
    WHERE (first_name || ' ' || last_name) ILIKE :first_name_pattern::text
      AND (first_name || ' ' || last_name) ILIKE :last_name_pattern::text
      AND first_name ILIKE :first_name_pattern::text
      AND last_name ILIKE :last_name_pattern::text
)
SELECT id, first_name, last_name FROM (
    (SELECT * FROM fast WHERE NOT (SELECT fallback FROM decision))
    UNION ALL
    (SELECT * FROM matches
     WHERE (SELECT fallback FROM decision)
       AND (NOT :has_after::boolean OR (first_name, id) > (:after_value::text, :after_id::uuid))
     ORDER BY first_name ASC, id ASC LIMIT :page_limit::bigint)
) page
ORDER BY first_name ASC, id ASC;
```

Esquema que la acompaña:

```sql
CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;
CREATE INDEX users_first_name_id_idx ON users (first_name, id);  -- uno por campo de orden
CREATE INDEX users_search_trgm_idx ON users
    USING gin ((first_name || ' ' || last_name) public.gin_trgm_ops);
```

Cada detalle evita un fallo medido; no simplificar:

| Detalle | Sin él |
|---|---|
| `scanned` es `NOT MATERIALIZED` | Se materializa entero y `fast` tiene que ordenarlo: siempre recorre las 10 000 filas |
| `fast`, `decision` y `matches` son `MATERIALIZED` | El respaldo se integra en el plan principal: recorre el índice ordenado en lugar del de trigramas y puede lanzar workers paralelos, cuyo arranque (~15 ms) se paga aunque la rama no se ejecute |
| `count(fast)` va antes que `count(scanned)` en el `AND` | Se cuenta la ventana aunque la página ya esté llena |
| La rama `fast` está condicionada por `NOT fallback` | Con el respaldo, sus filas se devolverían dos veces |
| **Un único** índice de trigramas sobre la expresión con todos los campos buscables, y una condición por filtro sobre esa expresión | Con un índice por columna, o uno de varias columnas, un filtro vacío (`'%'`) obliga a recorrer el índice entero de su columna: 250 ms en lugar de 0,7 ms. Sobre la misma expresión, PostgreSQL ignora la condición vacía |
| Las condiciones exactas por columna (`first_name ILIKE …`) además de las de la expresión | La expresión solo preselecciona candidatos; sin las exactas, un término podría coincidir a caballo entre dos campos |
| Extensión `WITH SCHEMA public` y operador `public.gin_trgm_ops` | El índice depende del `search_path`; las pruebas en esquemas aislados fallarían o borrarían la extensión |

Con un solo campo buscable, el índice es `USING gin (campo public.gin_trgm_ops)` y `matches` filtra solo `campo ILIKE :pattern`.

### Parámetros y validación

- Los patrones se construyen con [`database::contains_pattern`](crate::database::contains_pattern): `%`, `_` y `\` del valor dejan de ser comodines y un filtro ausente se convierte en `'%'`. Sin filtros, la misma consulta sirve para navegar: `fast` llena la página y el respaldo nunca se activa.
- `:scan_budget` recibe siempre [`SEARCH_SCAN_BUDGET`](crate::pagination::SEARCH_SCAN_BUDGET).
- Cada filtro exige **al menos 3 caracteres** (`#[validate(length(min = 3, max = …))]`, `422` si no): con menos no hay trigramas y el respaldo recorrería la tabla.
- Los filtros siguen formando parte del contexto firmado del cursor, como en la plantilla estable.

### Límites

- **Correlación:** si las coincidencias de un término frecuente están agrupadas lejos del cursor (todas al final del orden), las páginas anteriores al grupo pagan el respaldo con todas sus coincidencias. Es poco habitual y lo acota `REQUEST_TIMEOUT_SECONDS`.
- **Coste por página:** el peor caso crece con el tamaño de la tabla, aproximadamente con su raíz cuadrada. Con decenas de millones de filas, medir antes de adoptarla.
- **Acentos:** `camion` no encuentra `camión`. Requiere `unaccent` y una función inmutable: acordarlo antes.
- **Ordenación por relevancia:** fuera de esta plantilla.

### Pruebas

- `postgres_list_query_plans` reconoce la plantilla por `:scan_budget` y exige, con plan genérico: en `fast`, la posición en `Index Cond`, las dos ramas de `:has_after` y ningún `Sort`; en `matches`, un `Bitmap Index Scan` sobre un índice `*_trgm_idx`; en todo el plan, ningún recorrido secuencial ni workers paralelos. Nombrar el índice `<tabla>_search_trgm_idx`.
- La prueba de integración debe insertar más filas que el presupuesto **delante** de unas pocas coincidencias, para que el respaldo se ejecute, y comparar todas las variantes y páginas con una consulta de referencia.

## HMAC

`CURSOR_HMAC_KEY` contiene 32 bytes aleatorios codificados en Base64 estándar. No hay clave por defecto. Generarla una vez y conservarla de forma segura:

```sh
openssl rand -base64 32
```

Compartirla entre instancias; no regenerarla en cada arranque ni guardarla en Git o logs. La clave y los cursores no son tokens de login ni claves JWT.

Formato: `v1.<payload-base64url>.<firma-base64url>`, sin padding. HMAC-SHA256 firma el payload con dominio/versión. El payload contiene versión, recurso, filtros normalizados, orden, dirección y posición; no contiene el límite de página.

La firma se verifica con la biblioteca criptográfica y comparación en tiempo constante **antes de deserializar el payload**. Se rechazan cursores corruptos, sin firma, de otro recurso o contexto. La capa HTTP traduce estos fallos a `400 invalid_cursor` sin distinguir detalles criptográficos. El límite interno es de 4096 bytes; las integraciones HTTP deben validar además `after` no vacío y su longitud, devolviendo `422` para restricciones de entrada incumplidas.

HMAC proporciona integridad, **no confidencialidad**: el payload es legible. No introducir secretos. La rotación de clave invalida los cursores anteriores; no hay múltiples claves ni caducidad temporal automática.

## Autorización

Vincular al cursor los ámbitos que delimitan la consulta, como usuario, padre autorizado o tenant. SQL debe aplicar igualmente esas restricciones: un cursor firmado no acredita acceso. Solo compartir cursores entre aliases con idéntico recurso y contexto efectivo. No reutilizarlo entre cuentas o cambiar filtros/orden.

## Integrar y comprobar

1. Definir fila, filtros, orden y posición tipados e implementar `PaginationSpec`.
2. Normalizar y validar el DTO HTTP, moviendo sus datos a una entrada de aplicación.
3. En el caso de uso, establecer el ámbito autorizado y construir `PageQuery` con el firmante compartido.
4. Consultar como máximo `fetch_limit()` filas con SQL parametrizado, orden y desempate coherentes, siguiendo la plantilla de [SQL con planes estables](#sql-con-planes-estables) o, para filtros «contiene» sobre tablas globales, la de [búsqueda híbrida](#plantilla-de-búsqueda-híbrida).
5. Usar `into_page` sin reimplementar HMAC, codificación o recorte en la entidad.
6. Probar páginas vacías, límite exacto y fila adicional; continuación, empates, ambos sentidos, filtros, tokens manipulados y contextos ajenos. Probar el SQL real en una base aislada, además de los tests HTTP y del caso de uso, y comprobar su plan genérico.
