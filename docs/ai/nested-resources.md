# Política de recursos y rutas anidadas

## Alcance

Estas reglas definen las URLs y la ubicación del código de funcionalidades relacionadas. Anidar una ruta HTTP no obliga a anidar módulos Rust ni implica autorización, carga del padre o borrado en cascada.

## Diseño de URLs

- Usar nombres de recursos en plural y parámetros con sintaxis Axum `{id}`. Si hay varios identificadores en la misma ruta, usar nombres inequívocos como `{product_id}` y `{location_id}`.
- Anidar las operaciones de colección cuando el padre define su ámbito: `GET /products/{product_id}/locations` y `POST /products/{product_id}/locations`.
- Preferir rutas directas para operaciones sobre un elemento identificado por un UUID global: `GET`, `PATCH` y `DELETE /locations/{id}`. No repetir todos sus antecesores solo porque existan claves foráneas.
- Por defecto, incluir como máximo un padre en una ruta de colección. Una jerarquía más profunda requiere justificar en la documentación de la funcionalidad por qué todos los padres forman parte del contrato.
- Si el ámbito siempre es el usuario autenticado, preferir `/products` y obtener el propietario de `CurrentUser`, sin exigir `/users/{id}`. Las rutas por usuario se reservan para un contrato explícito; no habilitan por sí mismas acceso a otras cuentas.
- Evitar aliases redundantes salvo una razón documentada. El existente `GET /users/{id}/products` se conserva como ejemplo de nesting y alias del listado propio; no obliga a añadir creación o borrado anidados.

Los ejemplos de `locations` son orientativos: no son endpoints implementados.

## Dónde incluir el código

La funcionalidad pertenece al **módulo del recurso sobre el que opera**, no al módulo cuyo nombre aparece primero en la URL.

| Elemento | Ubicación |
|---|---|
| DTO, handler y reglas HTTP de una operación | `src/modules/<recurso>/features/<operacion>.rs` |
| Métodos de caso de uso y autorización | `src/modules/<recurso>/application/use_cases.rs` |
| Modelo y contrato de repositorio | `domain/model.rs` y `domain/repository.rs` del módulo del recurso hijo |
| Acceso concreto a PostgreSQL y Cornucopia | `src/modules/<recurso>/infrastructure/postgres_repository.rs` |
| Registro de rutas directas y anidadas del recurso | `src/modules/<recurso>/router.rs` |
| Composición de routers e inyección de dependencias | `src/bootstrap/` |
| Utilidades genéricas de autenticación, validación y paginación | `src/shared/`, sin reglas específicas de padres o entidades |

Ejemplo actual: `/users/{id}/products` tiene su handler en `products/features/list_user_products.rs`, su operación en `products/application/use_cases.rs` y su registro en `products/router.rs`, no en `users`. Bootstrap combina los routers; no contiene handlers ni reglas de autorización.

Si se incorporan ubicaciones como recurso con operaciones propias, sus slices y repositorio irán en `src/modules/locations/`, incluyendo el listado y la creación bajo `/products/{product_id}/locations`. No crear ese módulo únicamente para reflejar una relación SQL: si un dato es parte interna de un agregado sin operaciones propias, permanece en el módulo de ese agregado.

Usar `Router::nest` para agrupar un subrouter bajo un prefijo común. El documento OpenAPI debe declarar la **ruta completa**, no solo el sufijo. El router del padre no debe duplicar el registro del hijo. `nest` organiza URLs; los casos de uso siguen el contrato general de [arquitectura](engineering-decisions.md), independientemente de la anidación.

Cuando dos URLs son aliases con idéntico comportamiento, reutilizar el DTO, la consulta, el motor de paginación y los casos de uso correspondientes. La autorización del padre pertenece al caso de uso; el handler solo valida y adapta los parámetros y resultados. El caso de uso del alias comprueba el padre y reutiliza el listado propio, sin delegar entre handlers.

## Relaciones y autorización

- Validar los parámetros en la frontera HTTP. Un UUID válido identifica una entrada, no demuestra propiedad ni acceso.
- En colecciones anidadas, comprobar que el padre es accesible y aplicar su ámbito en SQL. Un padre autorizado sin hijos devuelve una página vacía; uno inexistente o ajeno devuelve `404` en recursos privados. No confundir ambos casos por obtener cero hijos.
- En la creación, tomar la relación del path autorizado, no de un identificador alternativo enviado en el body. El propietario sigue procediendo de `CurrentUser`, nunca de datos del cliente.
- En operaciones directas sobre un hijo, comprobar igualmente toda la relación necesaria para autorizar: por ejemplo, que su producto pertenece al usuario local autenticado. Aplicar la restricción en SQL, mediante joins o condiciones equivalentes, sin cargar filas ajenas para filtrarlas en memoria.
- Si una ruta incluye padre e hijo, exigir que estén relacionados y autorizados; no ignorar el padre. Para recursos privados, devolver el mismo `404` si el hijo no existe, pertenece a otro padre o es ajeno.
- `Router::nest` no hereda automáticamente la política de acceso del padre. Cada operación protegida declara su extractor `CurrentUser`, seguridad OpenAPI y configuración correspondiente del authorizer AWS.
- Vincular los cursores al padre y al contexto de acceso que delimitan la consulta, además de filtros y orden. Solo compartir cursores entre aliases con el mismo ámbito efectivo. Reutilizar `PageQuery`; no inventar formatos por ruta. Ver [paginación](pagination.md) y [autenticación](authentication.md).

En el alias actual de productos, el path debe coincidir con el UUID local autenticado; ese UUID ya forma parte del contexto firmado. No se añade otro formato de cursor.

## Comprobaciones al añadir una ruta

1. Documentar recurso responsable, URL completa, relación con el padre, política de acceso y cualquier excepción de anidación o alias.
2. Registrar una sola vez la ruta en el router del recurso y añadirla a OpenAPI con parámetros, respuestas y seguridad explícitos. Mantener el despliegue del gateway alineado.
3. Probar por HTTP autenticación, UUID inválido, padre inexistente/ajeno, colección vacía y, si corresponde, hijo de otro padre e intento de sustituir la relación en el body.
4. Probar con PostgreSQL aislado las restricciones de relaciones y propietario. En listados, comprobar continuación y rechazo de cursores de otro ámbito; en aliases, verificar equivalencia sin duplicar la implementación.

Esta política no cambia los endpoints públicos existentes de usuarios ni implementa ACL generales.

La prueba manual para revisar estas políticas al adoptar un modelo nuevo está en [evaluación de modelos](model-evaluation.md).
