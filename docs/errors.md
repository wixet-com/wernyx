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
| Fallo técnico: base de datos, red, dato inesperado | Adaptador | `ApplicationError::Internal` (vía `?`) → `500`, o `503` si PostgreSQL no está disponible (ver «Errores técnicos») |

No hay una variante genérica de «regla de negocio». Una regla que solo mira la petición es validación de entrada; una regla que mira lo guardado es un conflicto.

Usar `NotFound` en lugar de `Forbidden` cuando la respuesta revelaría la existencia de datos ajenos. Ante la duda entre ambas, `NotFound`.

## Conflictos

- `code` es estable, en `snake_case`, y describe el hecho desde el punto de vista del cliente: `email_taken`, `user_in_use`, `order_already_shipped`. Forma parte del contrato público: el cliente lo usa para decidir, así que no se renombra.
- `message` es un texto fijo en español para mostrar o registrar. No se traduce ni se configura: el contrato estable es `code` (y, en los errores de validación, el campo y el `code` de cada problema), y un cliente en otro idioma traduce a partir de ellos. Si aparece esa necesidad, se acordará una traducción en el núcleo antes que mensajes por aplicación. Ambos campos son `&'static str`: nunca incluyen valores recibidos, IDs ni datos de otras filas.
- Documentar cada `code` en la anotación OpenAPI del handler: `(status = 409, description = "`email_taken`: …", body = ApiErrorResponse)`.
- El caso de uso construye el `Conflict` a partir de un **enum de resultado del dominio** devuelto por el repositorio; el repositorio no conoce `ApplicationError`.

### Detectarlos sin carreras

La base de datos decide en la misma sentencia que escribe. No consultar primero y escribir después: entre ambas llamadas otra petición puede cambiar el estado.

1. **Restricción propia** (`UNIQUE`, `CHECK`, `EXCLUDE`, o una FK de la tabla que se escribe): declararla con nombre explícito en el esquema y traducir su violación en el adaptador con [`database::violated_constraint`](crate::database::violated_constraint):

   ```rust,ignore
   // domain/repository.rs
   pub enum UserCreation { Created(User), EmailTaken }

   // infrastructure/postgres_repository.rs
   match insert_user().bind(&client, &user.email, &user.name).one().await {
       Ok(row) => Ok(UserCreation::Created(row.into())),
       Err(error) if violated_constraint(&error) == Some("users_email_key") => {
           Ok(UserCreation::EmailTaken)
       }
       Err(error) => Err(error.into()),
   }

   // application/use_cases.rs
   match self.repository.create(user).await? {
       UserCreation::Created(user) => Ok(user),
       UserCreation::EmailTaken => Err(ApplicationError::Conflict {
           code: "email_taken",
           message: "El email ya está registrado",
       }),
   }
   ```

   Comparar siempre con el nombre de la restricción, nunca solo con el SQLSTATE: otra restricción de la misma clase es otro error y debe seguir siendo `500`.

2. **Fila referenciada desde otro módulo** (borrar un usuario que aún tiene pedidos): la FK está en la tabla del otro módulo y su nombre es un detalle de ese módulo, así que el adaptador del padre no lo compara. Reconocer la violación con [`database::is_referenced`](crate::database::is_referenced), que acepta tanto `ON DELETE RESTRICT` (23001) como `NO ACTION` (23503), y describir el hecho sin nombrar al otro módulo:

   ```rust,ignore
   pub enum UserDeletion { Deleted, NotFound, InUse }

   match delete_user_by_id().bind(&client, &id).await {
       Ok(0) => Ok(UserDeletion::NotFound),
       Ok(_) => Ok(UserDeletion::Deleted),
       Err(error) if is_referenced(&error) => Ok(UserDeletion::InUse),
       Err(error) => Err(error.into()),
   }
   // → Conflict { code: "user_in_use", message: "El usuario tiene datos asociados y no puede eliminarse" }
   ```

   Usarlo solo en una sentencia que borra filas propias o cambia su clave: ahí ese SQLSTATE solo puede significar que otra tabla las referencia. Si el cliente necesita saber qué le impide borrar, la operación que lo explica pertenece a un módulo que conoce a ambos (ver «Entre módulos» en `guides::application_structure`).

3. **Condición de estado** (pedido aún no enviado, saldo suficiente): `UPDATE … WHERE <condición> RETURNING` y distinguir «no existe» de «no cumple» en la misma sentencia o con un enum de resultado, según `guides::transactions`.

Probar cada conflicto contra PostgreSQL a través del router: estado inicial, respuesta `409` con su `code` y ausencia de cambios.

## Errores técnicos

Los errores que la aplicación no espera (repositorios, resolvers, cuerpo de [`database::transaction`](crate::database::transaction), `build_app`) viajan como [`anyhow::Error`](crate::anyhow), reexportado por `wx_api`. La biblioteca no conoce sus tipos: solo los registra y los traduce a una respuesta. El adaptador los propaga con `?`; no se crean tipos de error propios para ellos ni variantes nuevas de `ApplicationError`.

El núcleo decide la respuesta sin intervención de la aplicación:

| Causa en la cadena del error | Respuesta | Log |
|---|---|---|
| PostgreSQL no disponible: pool agotado o cerrado, conexión imposible o perdida, servidor apagándose o sin conexiones libres (`57P01`–`57P03`, `53300`) | `503 service_unavailable`: el cliente puede reintentar | `warn` «PostgreSQL no disponible» |
| Cualquier otra | `500 internal_error` | `error` «Error interno», con backtrace si se capturó |

[`database::is_unavailable`](crate::database::is_unavailable) hace esa clasificación y recorre la cadena de causas, así que funciona aunque el error llegue envuelto en `.context(…)`, en `ApplicationError::Internal` o en [`TransactionError`](crate::database::TransactionError). Un adaptador no HTTP (una cola, un cron) puede usarla para decidir si reintenta.

Los logs muestran la cadena de causas **sin datos de filas**: de los errores de PostgreSQL se conservan severidad, mensaje, SQLSTATE, restricción, tabla y columna, pero no `DETAIL` ni `HINT`, que incluyen valores (`Key (email)=(ana@example.com) already exists`). En los errores de datos (clase `22`) también se omite el mensaje, porque cita el valor rechazado. No registrar por cuenta propia `{error:#}` o `{error:?}` de un `anyhow::Error` que pueda contener un error de PostgreSQL: devolverlo y dejar que lo registre la frontera.

### Saber dónde ocurrió

Un `unwrap` indica la línea porque el pánico se produce allí. Con `?` el error sube hasta la frontera, pero `anyhow` puede guardar dónde se creó:

1. **Backtrace.** `anyhow` captura uno al crear el `anyhow::Error`, es decir, en el `?` del adaptador que convirtió el error de PostgreSQL o de red. Se activa al arrancar con `RUST_LIB_BACKTRACE=1` (solo errores) o `RUST_BACKTRACE=1` (también pánicos); sin ellas no se captura y no cuesta nada. El log «Error interno» añade entonces el campo `backtrace`. Los `503` no lo incluyen: no son un fallo del código.
2. **Archivo y línea en release.** El perfil `release` no incluye información de depuración, así que el backtrace solo muestra nombres de funciones, que normalmente bastan. Para archivo y línea, añadir `[profile.release] debug = "line-tables-only"` en el `Cargo.toml` de la aplicación. No cambia la velocidad, pero sí el tamaño: en la aplicación de referencia, con todas las features, el binario pasa de 21 MB a 95 MB (de 7 a 24 MB comprimido), lo que cuenta en el paquete de Lambda y en las imágenes de contenedor. Puede activarse solo en un despliegue de diagnóstico con `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, sin cambiar el `Cargo.toml`.
3. **Contexto.** `.context("creando el pedido")` en el adaptador añade un eslabón legible a la cadena, útil cuando la misma consulta se usa desde varios sitios. El texto es fijo: sin valores recibidos ni IDs.
4. **Correlación.** Cada log de una petición lleva el span con la ruta, el método y el `request_id`, que también se devuelve en la cabecera `x-request-id`.

Los resultados de negocio (`NotFound`, `Conflict`…) no son errores técnicos: no crean `anyhow::Error` ni capturan backtrace.

## Errores de arranque

[`run`](crate::run) devuelve [`wx_api::Error`](crate::Error), que `main` puede devolver tal cual (`async fn main() -> Result<(), wx_api::Error>`). Su `Debug`, que Rust imprime al salir con error, muestra el mensaje, la cadena de causas saneada y el backtrace si se capturó.

| Variante | Qué hacer |
|---|---|
| `Configuration(ConfigError)` | Corregir la variable; [`ConfigError::setting`](crate::ConfigError::setting) dice cuál. El mensaje nunca incluye el valor. |
| `DatabaseUnavailable` | PostgreSQL no respondió al comprobar la conexión: puede ser temporal. |
| `AuthenticationUnavailable` | El emisor de tokens no respondió o su JWKS no tiene claves para la configuración. |
| `Application` | Error propio de la aplicación: lo devolvió `build_app`, o el `main` lo envolvió (`.map_err(wx_api::Error::Application)`, p. ej. al leer secretos). |
| `Runtime` | No se pudo abrir el puerto, instalar las señales o atender Lambda. |

El enum es `#[non_exhaustive]`: un `match` necesita un brazo `_`. Si `build_app` devuelve con `?` un error de la biblioteca (por ejemplo, de `auth_service`), `run` conserva su variante.
