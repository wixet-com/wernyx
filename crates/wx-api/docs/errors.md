# Errores de negocio

Los casos de uso devuelven [`ApplicationError`](crate::application::ApplicationError) y el handler lo convierte en [`ApiError`](crate::http::ApiError) con `?`. Cada variante tiene un único código HTTP y el mismo sobre JSON (`code`, `message`), sin detalles internos.

## Qué variante usar

Elegir con esta tabla, en orden; la primera fila que encaje decide:

| La operación no puede completarse porque… | Dónde se decide | Resultado |
|---|---|---|
| La entrada no cumple una regla que depende **solo de la petición** (formato, longitud, rango, coherencia entre campos) | Frontera HTTP, con `validator` (incluido `#[validate(schema)]` para reglas entre campos) | `422 validation_error` |
| El recurso no existe, o la identidad **no debe saber que existe** (pertenece a otro propietario) | Caso de uso o SQL con el propietario | `ApplicationError::NotFound` → `404` |
| La identidad **puede saber que el recurso existe**, pero no realizar esa operación (lo lee, pero no puede editarlo) | Caso de uso | `ApplicationError::Forbidden` → `403` |
| Choca con el **estado guardado**: duplicado, tiene dependientes, estado que ya no lo permite, cupo agotado | SQL (restricción o sentencia condicional), traducido en el adaptador | `ApplicationError::Conflict { code, message }` → `409` |
| Fallo técnico: base de datos, red, dato inesperado | Adaptador | `ApplicationError::Internal` (vía `?`) → `500` |

No hay una variante genérica de «regla de negocio». Una regla que solo mira la petición es validación de entrada; una regla que mira lo guardado es un conflicto.

Usar `NotFound` en lugar de `Forbidden` cuando la respuesta revelaría la existencia de datos ajenos. Ante la duda entre ambas, `NotFound`.

## Conflictos

- `code` es estable, en `snake_case`, y describe el hecho desde el punto de vista del cliente: `user_has_products`, `email_taken`, `order_already_shipped`. Forma parte del contrato público: el cliente lo usa para decidir, así que no se renombra.
- `message` es un texto fijo en español para mostrar o registrar. Ambos campos son `&'static str`: nunca incluyen valores recibidos, IDs ni datos de otras filas.
- Documentar cada `code` en la anotación OpenAPI del handler: `(status = 409, description = "`user_has_products`: …", body = ApiErrorResponse)`.
- El caso de uso construye el `Conflict` a partir de un **enum de resultado del dominio** devuelto por el repositorio; el repositorio no conoce `ApplicationError`.

### Detectarlos sin carreras

La base de datos decide en la misma sentencia que escribe. No consultar primero y escribir después: entre ambas llamadas otra petición puede cambiar el estado.

1. **Restricción del esquema** (`UNIQUE`, `FOREIGN KEY`, `CHECK`, `EXCLUDE`): declararla con nombre explícito en el esquema y traducir su violación en el adaptador con [`database::violated_constraint`](crate::database::violated_constraint):

   ```rust,ignore
   // domain/repository.rs
   pub enum UserDeletion { Deleted, NotFound, HasProducts }

   // infrastructure/postgres_repository.rs
   match delete_user_by_id().bind(&client, &id).await {
       Ok(0) => Ok(UserDeletion::NotFound),
       Ok(_) => Ok(UserDeletion::Deleted),
       Err(error) if violated_constraint(&error) == Some("products_user_id_fkey") => {
           Ok(UserDeletion::HasProducts)
       }
       Err(error) => Err(error.into()),
   }

   // application/use_cases.rs
   match self.repository.delete(id).await? {
       UserDeletion::Deleted => Ok(()),
       UserDeletion::NotFound => Err(ApplicationError::NotFound),
       UserDeletion::HasProducts => Err(ApplicationError::Conflict {
           code: "user_has_products",
           message: "El usuario tiene productos y no puede eliminarse",
       }),
   }
   ```

   Comparar siempre con el nombre de la restricción, nunca solo con el SQLSTATE: otra restricción de la misma clase es otro error y debe seguir siendo `500`. Una FK `ON DELETE RESTRICT` informa `restrict_violation` (23001) y una `NO ACTION`, `foreign_key_violation` (23503); el helper reconoce ambas.

2. **Condición de estado** (pedido aún no enviado, saldo suficiente): `UPDATE … WHERE <condición> RETURNING` y distinguir «no existe» de «no cumple» en la misma sentencia o con un enum de resultado, según `guides::transactions`.

Probar cada conflicto contra PostgreSQL a través del router: estado inicial, respuesta `409` con su `code` y ausencia de cambios.
