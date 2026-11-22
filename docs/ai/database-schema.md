# Esquema de base de datos

Esta aplicación **no usa migraciones**. El esquema es declarativo: `sql/schema/schema.sql` describe el estado deseado completo y [pg-schema-diff](https://github.com/stripe/pg-schema-diff) calcula y aplica las sentencias necesarias para llevar cada base hasta él. No crear archivos de migración numerados, carpetas `migrations/` ni scripts `ALTER` para aplicar cambios.

`wx-api` no aplica ni comprueba el esquema al arrancar; esta convención es propia de la aplicación.

## Fuente única

| Archivo | Lo consume |
|---|---|
| `sql/schema/schema.sql` | pg-schema-diff (`--to-dir sql/schema`), Cornucopia (`cornucopia fresh`) y las pruebas PostgreSQL (`include_str!`) |
| `sql/queries/*.sql` | Cornucopia, que genera `crates/database` |

Mantener un único archivo de esquema con DDL plano, sin metacomandos de `psql`: las pruebas lo ejecutan con `batch_execute`. Dividirlo exigiría actualizar a la vez las pruebas y el comando de Cornucopia.

## Flujo de un cambio de esquema

1. Editar `sql/schema/schema.sql` con el estado final deseado. Respetar las reglas de identificadores (UUIDv7 generado por PostgreSQL, FKs UUID) y los índices que exijan las consultas de listado.
2. Regenerar Cornucopia desde el esquema, contra un servidor PostgreSQL 18 desechable:

   ```sh
   cornucopia fresh --url 'postgres://usuario:clave@localhost:5432' sql/schema/schema.sql
   ```

   No editar `crates/database` a mano.
3. Ejecutar las pruebas, incluidas las de PostgreSQL, que crean el esquema desde `schema.sql` en un esquema aislado, y las del flujo de esquema:

   ```sh
   TEST_DATABASE_URL='postgres://...' cargo test --test schema_tooling -- --ignored
   ```

   Comprueban, en una base temporal que crean y borran, que `apply` sobre una base vacía no tiene hazards y deja un `plan` vacío, y que `crates/database` coincide con lo que genera Cornucopia. Necesitan `pg-schema-diff` y `cornucopia` en el `PATH` (o `PG_SCHEMA_DIFF` / `CORNUCOPIA`). `tests/architecture.rs`, incluido en `cargo test`, rechaza además carpetas de migraciones, claves no UUIDv7, restricciones sin nombre, extensiones sin esquema y metacomandos de `psql`.
4. Revisar el plan contra la base de destino:

   ```sh
   pg-schema-diff plan --from-dsn "$DATABASE_URL" --to-dir sql/schema
   ```

5. Aplicarlo, autorizando explícitamente solo los hazards revisados:

   ```sh
   pg-schema-diff apply --from-dsn "$DATABASE_URL" --to-dir sql/schema --allow-hazards INDEX_BUILD
   ```

Una base nueva y vacía se prepara con el mismo `apply`; no hace falta `psql`.

Si la URL de conexión lleva `sslmode=require`, pg-schema-diff la usa tal cual. No incluir credenciales en comandos que queden en el historial o en logs compartidos; usar `PGPASSWORD` o un archivo de credenciales.

## Extensiones

Las extensiones también se declaran en `schema.sql`, con esquema explícito: `CREATE EXTENSION IF NOT EXISTS pg_trgm WITH SCHEMA public;`. Los objetos que dependen de ellas los referencian cualificados (`public.gin_trgm_ops`), para no depender del `search_path`; así funcionan igual en las pruebas, que crean las tablas en un esquema aislado. pg-schema-diff planifica el `CREATE EXTENSION` antes de los índices que la usan.

`pg_trgm` es una extensión de confianza (PostgreSQL 13+): basta con el privilegio `CREATE` sobre la base, sin superusuario. Una extensión que no sea de confianza exige que un administrador la instale antes de aplicar el plan; acordarlo antes de añadirla.

## Hazards

pg-schema-diff anota las sentencias peligrosas y `apply` falla si el plan contiene hazards no autorizados con `--allow-hazards`.

- `INDEX_BUILD`: habitual al añadir índices; se construyen con `CONCURRENTLY`. Autorizable tras revisar el tamaño de la tabla.
- `DELETES_DATA`: el plan borra una columna o tabla con datos. **Nunca se autoriza sin revisión humana**, aunque el cambio parezca un renombrado.
- Cualquier otro hazard (bloqueos, rendimiento, dependencias): leer su descripción en el plan y decidir de forma explícita. No autorizar hazards en bloque.

Los agentes de programación no ejecutan `apply` contra bases compartidas, remotas o de producción: solo contra bases locales o contenedores desechables. Presentan el plan para su revisión.

## Lo que pg-schema-diff no resuelve

La herramienta compara estructura, no datos. Comprobado en PostgreSQL 18:

| Cambio | Qué genera | Consecuencia |
|---|---|---|
| Renombrar una columna | `ADD COLUMN` nueva + `DROP COLUMN` antigua, con `DELETES_DATA` | Pérdida de los datos de la columna |
| Añadir una columna `NOT NULL` sin default a una tabla con filas | `ADD COLUMN ... NOT NULL`, sin hazard | La validación pasa (la base temporal no tiene datos), pero `apply` falla en la base real |
| Cambiar un tipo que requiere conversión o remapear referencias | Recreación o error | No se puede expresar de forma declarativa |

Además, `apply` **no es atómico**: ejecuta cada sentencia por separado (`CONCURRENTLY` no admite transacción) y, si una falla, la base queda con parte del plan aplicado. Corregir la causa y volver a ejecutar `plan`/`apply`: converge desde el estado real. No reparar la base a mano.

El plan se calcula contra cada base en el momento de aplicarlo: si dos entornos han divergido, reciben planes distintos. Revisar el plan de cada entorno, no solo el de desarrollo.

### Cambios que afectan a datos existentes

Se hacen en fases, cada una con su despliegue:

1. **Expand**: añadir lo nuevo de forma compatible (columna nullable o con default, tabla nueva) y desplegar código que escriba ambos formatos.
2. **Backfill**: completar los datos existentes con SQL idempotente, revisado y ejecutado por una persona. No se guarda como migración en el repositorio.
3. **Contract**: cuando el código ya no use lo antiguo, endurecer restricciones (`NOT NULL`) o eliminar lo obsoleto en `schema.sql`, revisando el `DELETES_DATA` correspondiente.

Un renombrado sigue el mismo procedimiento: columna nueva, copia de datos y eliminación de la antigua. Un agente que detecte que su cambio necesita transformar datos existentes debe detenerse y proponer las fases, no resolverlo editando `schema.sql` en un solo paso.

### Compatibilidad durante el despliegue

Mientras se despliega, la versión anterior del código puede seguir atendiendo peticiones contra el esquema nuevo. Aplicar primero los cambios aditivos y eliminar columnas, tablas o restricciones que la versión anterior use solo después de retirarla.
