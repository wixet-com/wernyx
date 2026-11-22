# Estructura e integración de aplicaciones

La biblioteca comparte mecanismos, no entidades ni un CRUD universal. La aplicación conserva sus módulos, casos de uso, contratos, SQL, esquema de base de datos, autorización y resolver de usuarios locales. El core prepara recursos, conecta la infraestructura común y ejecuta HTTP/Lambda.

## Composición

```text
main → wx_api::run(build_app)
         ├─ configuración, pool y firmante
         ├─ build_app: repositorios, resolver y routers propios
         └─ comprobación de base y ejecución del runtime
```

El factory recibe `Resources` y devuelve `Application<U>`. Reutiliza `resources.pool` y `resources.cursor_signer`, y construye el servicio de autenticación con `resources.auth_service(resolver).await`. Combina sus routers y OpenAPI y devuelve `Application::new(router, openapi, auth)`.

El factory se ejecuta una vez al inicio: no hay un registro dinámico de servicios ni callbacks nuevos por petición. `Application::into_router` permite probar el resultado sin listener. El ejemplo compilable `examples/minimal.rs` muestra las interfaces públicas sin depender de otra aplicación. Su resolver devuelve `None` deliberadamente; sustituirlo por resolución real antes de esperar acceso a `/me`.

## Estructura estándar de un módulo

La siguiente convención es reutilizable para aplicaciones que adopten esta base; la biblioteca no crea ni descubre estos directorios automáticamente.

```text
src/
  main.rs
  bootstrap/mod.rs
  modules/<recurso>/
    mod.rs
    domain/
      mod.rs
      model.rs
      repository.rs
      repository/pagination.rs    # Solo con listados paginados
    application/
      mod.rs
      use_cases.rs
    infrastructure/
      mod.rs
      postgres_repository.rs
    features/
      mod.rs
      <operacion>.rs
    router.rs
```

Los archivos `mod.rs` organizan módulos y exports; no introducen delegaciones. No crear operaciones o piezas vacías sin necesidad. Si un archivo crece, dividirlo dentro de su capa por responsabilidades.

## Responsabilidades y dependencias

- `features/`: DTO y handlers HTTP por operación. Deserializar, normalizar y validar entrada; cargar identidad cuando corresponda; llamar al caso de uso y traducir resultados. Usar `ValidatedJson`/`ValidatedQuery` y `ApiError` en esta frontera.
- `application/`: métodos de `UseCases` que implementan directamente las operaciones y llaman al contrato del repositorio. No volver a funciones `execute` junto a los handlers. Reciben entrada normalizada/validada e identidad confiable; aplican autorización, negocio y coordinación. No usan Axum, `CurrentUser` ni errores/códigos HTTP.
- `domain/`: modelos y contratos de repositorio/listado, sin PostgreSQL ni tipos generados. Los modelos pueden compartir salida con `Serialize` y `ToSchema` cuando el contrato público coincide; revisar campos nuevos como cambios de API. Separar respuestas cuando representación, seguridad o evolución lo exijan. Mantener DTO de entrada separados.
- `infrastructure/`: adaptadores concretos de persistencia y mapeo de resultados, con consultas parametrizadas. Aplicar relaciones/propietario en SQL y garantizar integridad y atomicidad; no cargar datos ajenos para filtrarlos en memoria.
- `router.rs`: rutas y declaración OpenAPI del recurso. Bootstrap combina módulos y selecciona las implementaciones concretas; no contiene reglas de negocio.

Un caso de uso válido no supone una operación autorizada. Si mañana lo invoca un CLI, ese adaptador debe proporcionar el mismo contrato de entrada e identidad. Las comprobaciones dependientes del estado deben usar SQL restringido o transacciones para evitar carreras.

Una operación que deba ser atómica es un único método del repositorio: primero una sola sentencia SQL; si no cabe, `database::transaction` dentro del adaptador. Si el caso de uso necesitara decidir entre escrituras, acordar el diseño antes de implementarlo. Ver [`guides::transactions`](crate::guides::transactions).

## Recursos anidados

- Usar nombres plurales y parámetros inequívocos. Anidar colecciones cuando el padre define su ámbito; para elementos con UUID global, preferir rutas directas sin repetir todos sus antecesores.
- Por defecto, como máximo un padre; documentar una necesidad contractual antes de añadir jerarquías profundas o aliases redundantes.
- La funcionalidad y el registro de rutas pertenecen al módulo del recurso sobre el que operan, no al primer nombre de la URL. `Router::nest` solo agrupa prefijos: no comprueba existencia, relaciones ni permisos.
- El caso de uso autoriza el padre; en recursos privados, un padre inexistente o ajeno devuelve un resultado que HTTP traduce a `404`. Un padre autorizado sin hijos devuelve una página vacía. Aplicar igualmente ese ámbito en SQL.
- En creación anidada, usar la relación del path autorizado, no un ID alternativo del body. Si una ruta contiene padre e hijo, comprobar la relación de ambos.
- La ruta directa de un hijo debe comprobar el acceso mediante sus relaciones. No confundir un UUID válido con permiso de acceso.
- Los aliases reutilizan casos de uso y motor de paginación, nunca delegaciones entre handlers. Vincular padre/contexto efectivo a los cursores.
- Declarar la ruta completa y su seguridad en OpenAPI y en la configuración del gateway. El nesting no hereda una política de acceso del padre.

## Procedimiento y pruebas

1. Aplicar esta distribución; definir primero contratos, reglas de acceso y límites de la operación.
2. Implementar modelos/repositorio en dominio, caso de uso en aplicación y adaptador en infraestructura.
3. Añadir DTO/handler, rutas y OpenAPI y conectar los módulos desde el factory. Reutilizar el core sin añadirle imports de entidades o SQL propios.
4. Probar casos de uso directamente con repositorios falsos; HTTP para extractores, validación y respuestas; persistencia contra una base aislada. No construir `Valid(...)` manualmente como sustituto del extractor HTTP.
5. Probar acceso ajeno, relaciones incorrectas, entradas inválidas y concurrencia cuando corresponda; en listados, filtros, empates y cursores de otro ámbito.
6. Ejecutar formato, compilación, tests y Clippy aplicables. Mantener esquema/consultas y código generado coordinados, sin editar manualmente este último.

Estas convenciones reducen decisiones estructurales repetitivas, pero no definen las reglas de negocio. Si una necesidad no encaja, acordar la excepción antes de introducir otra distribución. La elección concreta de almacenamiento, entidades e identificadores pertenece a cada aplicación.
