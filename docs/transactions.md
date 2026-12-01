# Atomicidad y transacciones

Una operación de un caso de uso que deba aplicarse entera o no aplicarse es **un único método del repositorio**. El caso de uso no abre, recibe ni confirma transacciones; la atomicidad es responsabilidad del adaptador de persistencia.

## Orden de decisión

Elegir la primera opción que resuelva la operación:

1. **Una sola sentencia SQL.** Es atómica por sí misma y Cornucopia la valida contra el esquema:
   - Varias escrituras en CTE: `WITH a AS (DELETE ...) DELETE ...`, `WITH p AS (INSERT ... RETURNING id) INSERT ... SELECT`.
   - Inserciones de varias filas con arrays: `INSERT ... SELECT * FROM unnest(:names::text[])`.
   - Reglas que dependen del estado actual como condición: `UPDATE stock SET qty = qty - :n WHERE id = :id AND qty >= :n RETURNING qty`.
2. **Una transacción explícita en el adaptador** con [`database::transaction`](crate::database::transaction), cuando la operación necesita varias sentencias que no pueden expresarse en una: por ejemplo, el adaptador recorre filas y elige entre consultas distintas según lo leído.
3. **Si el caso de uso necesita decidir con lógica de negocio entre escrituras**, detenerse y acordar el diseño. No pasar la transacción a la capa de aplicación ni crear un puerto transaccional ad hoc.

Las CTE modificadoras comparten instantánea: un sub-`DELETE` no ve las filas que inserta otro CTE de la misma sentencia. Las FK con `ON DELETE RESTRICT`/`NO ACTION` se comprueban al final de la sentencia completa, así que borrar hijos y padre en una CTE es válido. Probar estas suposiciones contra PostgreSQL, no darlas por hechas.

## Resultados tipados

Cuando una condición SQL puede no cumplirse por motivos de negocio, el repositorio devuelve un enum del dominio en lugar de un error genérico:

```rust,ignore
pub enum ReserveOutcome { Reserved { remaining: u32 }, InsufficientStock }
```

El caso de uso interpreta el resultado y decide la respuesta. Las violaciones esperables de restricciones (por ejemplo, unicidad `23505`) se traducen en el adaptador a resultados de este tipo; el resto de errores de PostgreSQL siguen siendo internos.

## Concurrencia

Una transacción no evita por sí sola las carreras de *leer → comprobar → escribir*. Con `ReadCommitted`, dos peticiones pueden leer el mismo stock y vender dos veces la misma unidad. Opciones, de preferida a menos preferida:

- `UPDATE` condicional que compruebe y escriba en la misma sentencia.
- `SELECT ... FOR UPDATE` dentro de la transacción antes de comprobar.
- `Isolation::Serializable`: PostgreSQL detecta la anomalía y el helper repite la transacción.

## `database::transaction`

```rust,ignore
use wx_api::database::{Isolation, transaction};

async fn create_with_tags(&self, owner: Uuid, item: &NewItem) -> anyhow::Result<Uuid> {
    let id = transaction(&self.pool, Isolation::ReadCommitted, &(owner, item), |tx, (owner, item)| {
        Box::pin(async move {
            let id = queries::items::insert().bind(tx, owner, &item.name).one().await?;
            for tag in &item.tags {
                queries::items::insert_tag().bind(tx, &id, tag).await?;
            }
            Ok(id)
        })
    })
    .await?;
    Ok(id)
}
```

`transaction` devuelve [`TransactionError`](crate::database::TransactionError): `RetriesExhausted { attempts, source }` si los conflictos de concurrencia persistieron en todos los intentos, o `Failed(error)` con cualquier otro error. Con `?` se convierte en `anyhow::Error` sin perder la cadena de causas, así que [`violated_constraint`](crate::database::violated_constraint), [`is_unavailable`](crate::database::is_unavailable) y el `503` de la frontera siguen funcionando. Un adaptador que quiera tratar la contención como resultado del dominio (por ejemplo, «inténtalo más tarde» con `Conflict`) hace `match` sobre `RetriesExhausted`; el resto, `?`.

Contrato:

| Situación | Comportamiento |
|---|---|
| El cuerpo devuelve `Ok` | `COMMIT` |
| El cuerpo devuelve `Err`, incluido un `?` intermedio | `ROLLBACK` explícito y se devuelve el error original |
| Pánico o cancelación del futuro (por ejemplo, por el límite de tiempo de la petición) | La transacción se deshace antes de que la conexión vuelva a usarse |
| Fallo de serialización `40001` o deadlock `40P01`, en el cuerpo o en el `COMMIT` | Repite la transacción completa, hasta `MAX_TRANSACTION_ATTEMPTS` (3) intentos, con una espera breve; cada reintento se registra como `WARN`. Si el último falla: `TransactionError::RetriesExhausted` |
| Cualquier otro error | Sin reintento: `TransactionError::Failed` |

Reglas de uso:

- **El cuerpo puede ejecutarse varias veces.** Dentro solo va SQL: nunca llamadas HTTP, correos, colas ni otros efectos externos.
- **Pasar los datos por `input`.** El cuerpo recibe `&I`; usar una referencia o una tupla de referencias (`&(owner, item)`). Capturar referencias directamente en el closure no compila con esta firma, y clonar en cada intento no es necesario.
- **Fijar siempre el aislamiento.** `ReadCommitted` salvo que la operación necesite otro; documentar el motivo cuando se use `Serializable`.
- Todas las sentencias usan `tx`, nunca otro cliente del pool: una segunda conexión queda fuera de la transacción.
- Mantener la transacción corta: sin esperas ni trabajo de CPU largo con la transacción abierta.

## Lo que no se hace

- Pasar `Transaction`, `Client` o `Pool` a `domain/` o `application/`.
- Hacer varios `pool.get()` en una operación que deba ser atómica.
- Abrir una transacción que abarque repositorios de varios módulos, o escribir desde un módulo en tablas de otro. Cada módulo escribe solo sus tablas; una operación que cruza módulos se compone con pasos atómicos de cada uno, idempotentes para poder repetirla si falla a medias (ver «Entre módulos» en `guides::application_structure`).
- Comprobar una regla en Rust entre dos llamadas al repositorio y escribir después.

## Pruebas

- Casos de uso: repositorios falsos que devuelvan cada resultado tipado.
- Adaptador, contra PostgreSQL en un esquema aislado: provocar un fallo en la última escritura (por ejemplo, con un trigger temporal que lance una excepción) y comprobar que no queda ninguna escritura anterior. Una prueba que solo cubre el camino feliz no demuestra atomicidad.
