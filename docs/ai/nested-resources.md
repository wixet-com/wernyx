# Rutas anidadas de esta aplicación

La política genérica de diseño y ubicación de recursos está en la sección de recursos anidados de la [guía de estructura de wx-api](../../crates/wx-api/docs/application-structure.md#recursos-anidados). Usar esa guía como fuente canónica; esta nota describe el ejemplo concreto del backend.

## Alias de productos propios

`GET /users/{id}/products` se registra con `Router::nest` en `src/modules/products/router.rs` y se declara con su ruta completa y seguridad en OpenAPI.

- Handler y DTO compartido de listado: `products/features/`.
- Autorización y operación: `products/application/use_cases.rs`.
- Contratos: `products/domain/`.
- SQL restringido por propietario: `products/infrastructure/postgres_repository.rs`.

La operación pertenece a productos aunque la URL empiece por usuarios. El caso de uso exige que el padre corresponda al UUID local autenticado; otro UUID devuelve un resultado que HTTP traduce a `404`, sin consultar productos ajenos. Sin autenticación, `401`.

Reutiliza el listado propio de `GET /products`, sus filtros, orden y motor de paginación. Ambas URLs comparten cursores para el mismo ámbito efectivo, sin otra consulta ni formato. No delegar entre handlers ni usar el ID del path como propietario sin autorizarlo.

El alias no amplía permisos, no protege automáticamente las operaciones públicas del padre y no obliga a crear POST/DELETE anidados. Mantener su authorizer AWS alineado con OpenAPI si se despliega con ese provider.

## Ejemplo futuro y evaluación

Las rutas de ubicaciones bajo productos son solo un ejemplo de diseño y el encargo de [evaluación de modelos](model-evaluation.md), no endpoints implementados. Si se añaden, seguir la plantilla y política de colecciones anidadas/elementos directos del core, con autorización sobre las relaciones.

Las pruebas actuales cubren equivalencia del alias, continuación y acceso a otro padre. Ver las notas de [paginación](pagination.md) y [autenticación](authentication.md) para sus contratos específicos.
