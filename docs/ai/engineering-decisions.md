# Contratos de arquitectura y persistencia

## Alcance y responsabilidades

La aplicación es una API web organizada por módulos y funcionalidades verticales, con arquitectura hexagonal simplificada.

- `src/bootstrap/`: configuración, inyección de dependencias y composición de routers.
- `src/modules/<recurso>/features/`: DTO y handlers HTTP específicos de cada operación.
- `src/modules/<recurso>/application/use_cases.rs`: entradas de aplicación y métodos de caso de uso del módulo, independientes de HTTP. `application/mod.rs` declara el módulo y reexporta sus tipos, sin añadir delegaciones.
- `src/modules/<recurso>/domain/model.rs`: modelos del módulo. `domain/mod.rs` declara los módulos de modelos y contratos.
- `src/modules/<recurso>/domain/repository.rs`: contrato de acceso a datos y tipos de consulta; no contiene implementaciones PostgreSQL ni importa Cornucopia o el pool. Su especificación tipada de paginación está en `domain/repository/pagination.rs`.
- `src/modules/<recurso>/infrastructure/postgres_repository.rs`: adaptador PostgreSQL que implementa el contrato con Cornucopia y el pool. `infrastructure/mod.rs` reexporta la implementación para composición.
- `src/shared/`: infraestructura reutilizable, sin reglas específicas de entidades.

## Estructura estándar de un módulo

Los módulos nuevos con recursos persistidos siguen esta estructura, como `users` y `products`. No elegir una distribución diferente para cada entidad ni añadir capas de ejecución por reorganizar archivos.

```text
src/modules/<recurso>/
  mod.rs
  domain/
    mod.rs
    model.rs
    repository.rs
    repository/
      pagination.rs             # Solo si hay listados paginados
  application/
    mod.rs
    use_cases.rs
  infrastructure/
    mod.rs
    postgres_repository.rs
  features/
    mod.rs
    <operacion>.rs              # DTO y handler HTTP
  router.rs
```

Los tests pueden ir en módulos de pruebas o archivos dedicados, sin mezclar sus dobles con código de producción. No crear operaciones, DTO o especificaciones de paginación que el recurso no necesite. El crecimiento puede requerir dividir archivos dentro de una capa, no otra estructura por entidad ni delegaciones adicionales.

### Procedimiento para añadir una funcionalidad

1. Consultar el módulo existente más parecido y aplicar esta distribución. Para ownership y nesting, usar `products` como referencia y consultar las políticas relacionadas.
2. Definir modelos, contrato del repositorio y tipos de consulta en `domain/`, sin detalles de PostgreSQL.
3. Implementar los métodos de `UseCases` en `application/`, incluida la autorización. Recibir entrada validada e identidad confiable sin extractores HTTP.
4. Implementar el contrato en `infrastructure/` con consultas parametrizadas. Si cambian el esquema o las consultas, añadir las migraciones y regenerar Cornucopia.
5. Añadir DTO y handler por operación en `features/`: validar entrada, obtener identidad cuando corresponda, invocar el caso de uso y traducir el resultado a HTTP.
6. Registrar rutas y OpenAPI en `router.rs`, declarar el módulo y conectar la implementación desde bootstrap. Reutilizar infraestructura compartida y mantener la configuración del gateway alineada.
7. Probar casos de uso directamente, frontera HTTP y SQL contra PostgreSQL aislado; ejecutar formato, tests y Clippy aplicables. Comprobar que las dependencias de `domain/` y `application/` no apuntan a los adaptadores concretos.

La ubicación de las piezas es una convención ya decidida. Los filtros, reglas de negocio, autorización, transacciones y consultas de cada funcionalidad sí requieren análisis específico. Si una necesidad no encaja en el patrón, señalar la incompatibilidad y acordar la excepción antes de introducir otra organización.

## Handlers y casos de uso

- Toda operación pasa por handler → caso de uso → contrato del repositorio, incluso si inicialmente el caso de uso solo delega. El handler no invoca ni coordina repositorios; bootstrap puede conectarlos al componer las dependencias.
- El handler adapta HTTP: extractores, entrada normalizada y validada, carga del usuario cuando corresponda, invocación del caso de uso y traducción del resultado a respuesta HTTP.
- El repositorio consulta y modifica datos, aplicando las restricciones SQL correspondientes; no contiene coordinación de negocio compleja.
- `application::UseCases<R>` mantiene privadas las dependencias del módulo. Sus métodos implementan directamente las operaciones y llaman al contrato del repositorio: no son una fachada que vuelva a funciones `execute` en los archivos de los handlers. El router construye este estado con el repositorio y el firmante de cursores. Bootstrap selecciona y crea las implementaciones concretas de `infrastructure`.
- Mantener métodos pequeños, sin factories ni jerarquías adicionales. El caso de uso puede compartir los modelos del módulo; no obliga a duplicar modelos de salida. Si crece `application/use_cases.rs`, distribuir las implementaciones por operación dentro de `application/`, manteniendo el mismo recorrido y sin añadir otra capa de delegación.
- El caso de uso recibe datos ya normalizados y validados según un contrato de entrada explícito: campos requeridos presentes, formatos y longitudes correctos. No repite esas validaciones.
- Recibe identidad confiable mediante datos o tipos independientes de HTTP, no mediante `CurrentUser` ni otros extractores. Cualquier adaptador futuro, incluido un CLI, debe cumplir el mismo contrato de entrada e identidad.
- El caso de uso aplica autorización, reglas de negocio y coordinación. La validez de un UUID o email no implica permiso para realizar la operación.
- No recibe ni devuelve tipos de Axum, DTO ligados a extractores, `ApiError`, respuestas HTTP o códigos de estado. Devuelve modelos, resultados y errores independientes del transporte; el handler los traduce sin exponer detalles internos.
- Los errores compartidos `ApplicationError` y `PaginationError` implementan `Display` y `std::error::Error`; los errores internos conservan su causa. La conversión a `ApiError` pertenece a `shared::http`, no a los casos de uso ni al motor de paginación.
- Utiliza el contrato del repositorio, nunca tipos generados por Cornucopia. Mantener las restricciones de acceso en SQL y usar consultas atómicas o transacciones para evitar carreras entre comprobaciones y modificaciones. Definir explícitamente la frontera transaccional cuando corresponda.
- Probar casos de uso directamente con repositorios falsos, sin peticiones HTTP; mantener pruebas HTTP para autenticación, validación y traducción de respuestas, y PostgreSQL aislado para persistencia e integridad.

Todas las operaciones de usuarios y productos, incluido `/me` y el alias anidado, usan casos de uso. Los providers y la hidratación siguen formando parte de la infraestructura de autenticación, no de la operación HTTP de `/me`.

## Modelos del módulo y respuestas

El recorrido habitual es:

```text
Tipo generado por Cornucopia → Modelo del módulo → JSON
                              negocio + salida
```

- Los tipos generados permanecen dentro de persistencia, no se exponen directamente como contrato HTTP.
- Un modelo de `src/modules/<recurso>/domain/model.rs` puede compartir negocio y salida mediante `Serialize` y `ToSchema` si ambos contratos coinciden. La ubicación en `domain/` no elimina ese acoplamiento deliberado de representación ni exige duplicar modelos.
- No crear DTO de salida ni conversiones idénticas por sistema.
- Mantener separados los DTO de entrada: los campos admitidos no tienen por qué coincidir con los devueltos.
- Revisar los campos nuevos de modelos serializados como cambios del contrato público. No exponer información interna o sensible.
- Definir modelos de respuesta o proyecciones específicos cuando se necesiten campos, estructura o evolución distintos. No imponer un modelo completo único por entidad.

## SQL y generación

- `bootstrap/database.rs` configura el pool según la URL: `sslmode` ausente o `disable` usa `NoTls`; `require` usa TLS obligatorio con raíces públicas de Mozilla y verificación de hostname. No hay fallback sin cifrado, ni selección por hostname. Rechazar `prefer`, modos desconocidos o `sslmode` duplicado; no exponer credenciales en errores de configuración. La configuración de CA privadas o autenticación TLS de cliente queda fuera del soporte actual.

- Usar PostgreSQL y consultas SQL explícitas y parametrizadas con Cornucopia. La implementación actual no usa ORM.
- Seleccionar campos explícitos según cada operación. Usar proyecciones, joins, filtros y agregaciones cuando corresponda; no cargar datos innecesarios para descartarlos después.
- La consulta sirve al contrato público declarado. Una columna nueva en el esquema no debe publicarse automáticamente.
- Aplicar restricciones de propietario y relaciones en SQL. La validación HTTP y las firmas de cursor no sustituyen autorización ni consultas parametrizadas.
- Mantener consultas, mapeos y migraciones coordinados. Regenerar Cornucopia contra el esquema actualizado; no editar manualmente su código generado.
- La generación comprueba las consultas contra un esquema; Cargo no verifica que una base desplegada tenga las migraciones aplicadas.
- Comprobar índices, planes de consulta, volumen y viajes a la base cuando el rendimiento sea relevante; SQL directo no garantiza por sí mismo un mejor rendimiento.
- Mantener la coordinación de negocio y efectos externos fuera de persistencia.

## Referencias

Aplicar también los contratos de [autenticación](authentication.md), [paginación](pagination.md) y [recursos anidados](nested-resources.md).
