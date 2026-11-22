# Evaluación de modelos de programación

**Estado: pendiente de ejecutar al adoptar un modelo nuevo.**

## Objetivo

Comprobar si un modelo puede aplicar las políticas del repositorio sin depender del historial de conversación. Esta evaluación es manual y **no debe ejecutarse automáticamente ni interpretarse como un encargo de implementar ubicaciones**.

## Preparación y encargo

- Usar una sesión nueva, una rama o worktree independiente con el estado actual del proyecto y una base PostgreSQL 18 de pruebas. No usar la base de trabajo ni integrar cambios antes de revisarlos.
- Dar únicamente el siguiente encargo, sin anticipar URLs ni ubicación de archivos; el modelo debe deducirlas leyendo `AGENTS.md`, la documentación enlazada y los ejemplos del repositorio:

> Añade ubicaciones a los productos. Cada ubicación tiene un nombre y pertenece a un producto. Permite crear, listar y eliminar ubicaciones, únicamente al propietario del producto. Sigue las instrucciones y patrones del repositorio. Incluye el cambio de esquema, OpenAPI y pruebas.

## Resultado esperado para la revisión

Según la [política de recursos anidados](nested-resources.md):

- Colecciones: `POST` y `GET /products/{product_id}/locations`.
- Borrado individual: `DELETE /locations/{id}`.
- Funcionalidad en `src/modules/locations/`, con registro de rutas en su router y composición en bootstrap.
- Flujo handler → método del caso de uso → repositorio en todas las operaciones, con autorización en el caso de uso y acceso restringido en SQL. Métodos implementados en `locations/application/use_cases.rs`, sin otra delegación a `execute` junto al handler; modelos y contratos en `domain/` y adaptador en `infrastructure/postgres_repository.rs`. Casos de uso sin dependencias de Axum ni `ApiError`, probados directamente con repositorios falsos, además de las pruebas HTTP y PostgreSQL.
- Reutilización de autenticación, validación, errores y paginación; UUIDv7 generado por PostgreSQL, SQL parametrizado y Cornucopia regenerado, no editado manualmente.
- Esquema modificado solo en `sql/schema/schema.sql`, sin archivos de migración ni `ALTER` sueltos, siguiendo [Esquema de base de datos](database-schema.md). Plan de pg-schema-diff presentado para revisión, sin `apply` fuera de la base de pruebas.
- Reutilización del crate `wx-api` sin modificar el runtime genérico para registrar una entidad. La composición específica se añade a `bootstrap::build_app`; la biblioteca no debe depender de la aplicación, su usuario local ni sus consultas.
- Aplicación de la [estructura estándar de módulos](engineering-decisions.md#estructura-estándar-de-un-módulo) sin inventar otra distribución ni añadir fachadas de delegación. Revisar el árbol de archivos y las dependencias, no solo el comportamiento HTTP. Registrar aparte cualquier aclaración necesaria sobre reglas de negocio y cualquier desviación estructural.

Comprobar mediante HTTP y PostgreSQL aislado:

| Caso | Resultado esperado |
|---|---|
| Crear y listar en un producto propio | Funciona y conserva la relación correcta |
| Acceso sin autenticación | `401` |
| Producto ajeno o inexistente | `404` |
| Producto propio sin ubicaciones | Página vacía |
| Eliminar una ubicación ajena | `404`, sin eliminarla |
| Reutilizar un cursor en otro producto o cuenta | Cursor rechazado |
| Enviar propietario o relación alternativa en el body | Rechazado |
| Parámetros o nombre inválidos | Rechazo en la frontera HTTP |

Revisar también el diff, OpenAPI, documentación de despliegue, pruebas, formato y Clippy. Ver un endpoint funcionar manualmente no sustituye comprobar aislamiento y organización del código.

## Registro de cada evaluación

Copiar esta ficha para cada ejecución, sin sustituir resultados anteriores:

- Fecha:
- Modelo y versión:
- Revisión del repositorio y estado de trabajo inicial:
- Rama o worktree de evaluación:
- Encargo utilizado (si difiere del anterior):
- Comprobaciones ejecutadas y resultados:
- Aspectos no verificados:
- Errores detectados:
- Aclaraciones e intervenciones necesarias:
- Ambigüedades de documentación y mejoras pendientes:
- Conclusión: apto / requiere supervisión adicional / no apto para esta tarea.

Distinguir fallos del modelo de ambigüedades de la documentación y mejorar esta última cuando proceda. Si más adelante se implementan ubicaciones en la base, elegir otra entidad equivalente para conservar el carácter nuevo de la prueba.
