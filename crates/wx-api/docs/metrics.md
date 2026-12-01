# Métricas OpenTelemetry

El core depende siempre de la **API** de OpenTelemetry y registra métricas HTTP y del pool de PostgreSQL. Sin un proveedor instalado, los instrumentos no hacen nada. La feature `otel` añade el SDK y dos exportadores, OTLP y CloudWatch EMF; [`run`](crate::run) configura el elegido y lo instala como proveedor global. Las métricas de la aplicación no cambian con el exportador: se elige solo por configuración.

## Activación

Compilar con `--features otel` y definir:

| Variable | Uso |
|---|---|
| `OTEL_SERVICE_NAME` | Obligatoria con `otel`; sin ella, el arranque falla en lugar de publicar `unknown_service`. Con EMF es además el namespace de CloudWatch (hasta 255 caracteres ASCII imprimibles) |
| `OTEL_METRICS_EXPORTER` | `otlp` (por defecto) o `emf`; ver [`guides::metrics_export`](crate::guides::metrics_export). Otro valor o una lista detienen el arranque |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | Solo OTLP. Base del collector OTLP/HTTP; `http://localhost:4318` por defecto. Se añade `/v1/metrics` |
| `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT` | Solo OTLP. URL completa para métricas, si difiere de la base |
| `OTEL_EXPORTER_OTLP_HEADERS` | Solo OTLP. Cabeceras del backend, p. ej. claves de API. No se registran |
| `OTEL_EXPORTER_OTLP_TIMEOUT` | Solo OTLP. Tiempo máximo por exportación, en milisegundos |
| `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE` | Solo OTLP. `cumulative` (por defecto) o `delta`; ver [`guides::metrics_export`](crate::guides::metrics_export). EMF usa siempre `delta` |
| `OTEL_METRIC_EXPORT_INTERVAL` | Intervalo de exportación en milisegundos; 60 000 por defecto |
| `OTEL_RESOURCE_ATTRIBUTES` | Atributos del recurso, p. ej. `service.version=1.4.0,deployment.environment.name=prod`. Lo declarado aquí prevalece sobre los atributos que añade el core |
| `OTEL_SDK_DISABLED` | `true` desactiva las métricas sin recompilar; solo admite `true` o `false` |

Los errores de exportación no detienen la API: el SDK los registra mediante `tracing` (target `opentelemetry*`). Durante la parada ordenada se exportan las métricas pendientes, con un límite de 5 s.

El recurso incluye siempre `service.instance.id`, un UUID distinto por proceso. Cada contenedor o entorno de Lambda acumula sus propios contadores: sin ese identificador, varios procesos escribirían en la misma serie y el backend vería saltos y reinicios.

## Exportación

Cómo viaja una medición hasta el backend, las diferencias entre OTLP y CloudWatch EMF, la exportación por invocación en Lambda, la temporalidad, el coste en CloudWatch y el impacto en rendimiento: [`guides::metrics_export`](crate::guides::metrics_export).

En resumen: con destino CloudWatch y despliegue en Lambda, `OTEL_METRICS_EXPORTER=emf`; con otro backend o en contenedores, `otlp` con un collector. En Lambda, ambos exportan al terminar cada invocación, después de entregar la respuesta.

## Métricas del core

Siguen las convenciones semánticas de OpenTelemetry:

| Métrica | Tipo | Atributos |
|---|---|---|
| `http.server.request.duration` (s) | Histograma | `http.request.method`, `http.route`, `http.response.status_code`, `url.scheme`, `error.type` en `5xx` |
| `http.server.active_requests` | UpDownCounter | `http.request.method`, `url.scheme` |
| `db.client.connection.count` | UpDownCounter observable | `db.client.connection.state` (`idle`/`used`), `db.client.connection.pool.name` |
| `db.client.connection.max` | UpDownCounter observable | `db.client.connection.pool.name` |
| `db.client.connection.pending_requests` | UpDownCounter observable | `db.client.connection.pool.name` |
| `mcp.server.operation.duration` (s) | Histograma | Solo con `.mcp()`: `mcp.method.name` (`tools/call`), `gen_ai.tool.name` (una tool registrada), `error.type` si falla (`invalid_arguments`, `validation_error`, `not_found`, `forbidden`, `conflict`, `invalid_cursor`, `service_unavailable`, `internal_error`) |

- `http.route` es la plantilla de Axum (`/users/{id}`), nunca la ruta concreta. Las rutas desconocidas (`404` sin plantilla) omiten el atributo.
- Los métodos no estándar se agrupan como `_OTHER`.
- Las métricas incluyen los `500` por pánico y los `503` por límite de tiempo. Una petición cancelada por el cliente deja de contar como activa, pero no registra duración.
- Las sondas `/health` y los preflight CORS no se miden.
- Cada llamada a una tool MCP cuenta en `http.server.request.duration` (`POST /mcp`) y en `mcp.server.operation.duration`, que distingue la tool y el resultado de negocio: un error de una tool responde HTTP `200` con `isError`. Las tools desconocidas no se registran, porque su nombre lo elige el cliente.
- Los buckets del histograma son los recomendados: 5 ms a 10 s.
- En el runtime Lambda solo se registra `http.server.request.duration`. Las métricas de estado (peticiones en curso y pool) no aportan en Lambda: el envío ocurre después de responder, cuando no hay peticiones en curso, y cada entorno tiene un pool propio de vida corta. Solo añadirían líneas de log y métricas facturadas en cada invocación.

## Métricas de negocio

Las métricas del core ya cubren tráfico, latencia y errores de **todas** las rutas. Una métrica de negocio solo se añade cuando aporta algo que esas no muestran. Seguir estas reglas sin reinterpretarlas.

### Cuándo añadir una

Aplicar la primera fila que encaje:

| Situación | Decisión | Ejemplo |
|---|---|---|
| El hecho equivale a una ruta y un código HTTP | **No añadir**: ya es `http.server.request.duration` con `http.route` y `http.response.status_code` | Producto creado = `POST /products` con `201` |
| El hecho ocurre sin ruta propia, dentro de otra operación | **Añadir siempre** un contador | Alta automática en el primer acceso (`users.provisioned`), reintento, uso de un proveedor alternativo |
| Una regla de negocio rechaza por motivos distintos que comparten código HTTP | Añadir **solo si la tarea lo pide**: contador con el motivo como atributo | `orders.rejected` con `orders.rejection_reason` |
| Magnitud de negocio de una operación confirmada | Añadir **solo si la tarea lo pide**: histograma | Artículos por pedido (`orders.items`) |
| Estado actual: totales, stock, pendientes | **No añadir**: se consulta en SQL o BI. Nunca instrumentos observables que consulten la base | Número de usuarios |
| Duración de un paso interno: una consulta, una llamada externa | **No añadir**: corresponde a trazas | Tiempo de una consulta |
| Importes monetarios | **Detenerse y acordar** moneda, unidad y precisión | Facturación |

### Convenciones fijas

| Elemento | Regla |
|---|---|
| Struct | `<Módulo>Metrics` en `src/modules/<módulo>/application/metrics.rs`. Solo si el hecho lo conoce un adaptador sin caso de uso (p. ej. un `UserResolver`), en `infrastructure/metrics.rs`. Se reexporta desde el `mod.rs` de su capa |
| Constructor | `new(meter: &Meter)` crea todos los instrumentos. Deriva `Clone` |
| Meter | `wx_api::metrics::meter("<módulo>")`, creado en `build_app` y pasado al constructor de quien registra (`router` → `UseCases::new`, o el adaptador) |
| Métodos | Uno por hecho, con nombre del hecho (`rejected`, `confirmed`). Reciben enums o números, nunca `&str`, `String` ni `KeyValue`: los atributos se construyen dentro |
| Nombre de contador | `<módulo>.<hecho en participio>`: `users.provisioned`, `orders.rejected` |
| Nombre de histograma | `<módulo>.<magnitud>`: `orders.items` |
| Unidad | Recuentos: `{<entidad en singular>}` (`{user}`, `{order}`, `{item}`). Magnitudes: UCUM (`s`, `By`) |
| Tipo | `u64_counter` para hechos; `u64_histogram` para cantidades enteras y `f64_histogram` para continuas, siempre con `with_boundaries` explícitos |
| Atributos | Como máximo dos. Clave `<módulo>.<atributo>`; valor de un enum cerrado con `as_str()`. Nunca IDs, emails, textos recibidos ni mensajes de error |
| Descripción | Una frase en español con `with_description` |
| Momento | Después de que el repositorio confirme el resultado. Nunca antes de escribir ni dentro del cuerpo de `database::transaction`, que puede repetirse. Si solo el SQL sabe qué ocurrió, devolverlo en el resultado (p. ej. `RETURNING (xmax = 0) AS inserted` en un `INSERT … ON CONFLICT`) |

Usar `wx_api::opentelemetry` en lugar de añadir otra dependencia: dos versiones de la API no comparten proveedor y las métricas se perderían sin error. Un `Meter` obtenido fuera de `build_app` (antes de que `run` instale el proveedor) no exporta nada.

### Ejemplo completo

Supongamos que la tarea pide medir los pedidos rechazados por motivo y el tamaño de los confirmados.

```rust,ignore
// src/modules/orders/application/metrics.rs
use wx_api::opentelemetry::{
    KeyValue,
    metrics::{Counter, Histogram, Meter},
};

/// Motivos de rechazo: lista cerrada, nunca texto recibido.
#[derive(Debug, Clone, Copy)]
pub enum RejectionReason {
    OutOfStock,
    CreditLimit,
}

impl RejectionReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::OutOfStock => "out_of_stock",
            Self::CreditLimit => "credit_limit",
        }
    }
}

#[derive(Clone)]
pub struct OrderMetrics {
    rejected: Counter<u64>,
    items: Histogram<u64>,
}

impl OrderMetrics {
    pub fn new(meter: &Meter) -> Self {
        Self {
            rejected: meter
                .u64_counter("orders.rejected")
                .with_unit("{order}")
                .with_description("Pedidos rechazados por una regla de negocio")
                .build(),
            items: meter
                .u64_histogram("orders.items")
                .with_unit("{item}")
                .with_description("Artículos por pedido confirmado")
                .with_boundaries(vec![1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0])
                .build(),
        }
    }

    pub fn rejected(&self, reason: RejectionReason) {
        let attributes = [KeyValue::new("orders.rejection_reason", reason.as_str())];
        self.rejected.add(1, &attributes);
    }

    pub fn confirmed(&self, items: u64) {
        self.items.record(items, &[]);
    }
}
```

El caso de uso registra según el enum de resultado del repositorio, después de que la sentencia haya terminado:

```rust,ignore
// src/modules/orders/application/use_cases.rs
pub async fn place_order(&self, customer: Uuid, order: NewOrder) -> Result<Order, ApplicationError> {
    let items = order.lines.len() as u64;
    match self.repository.place(customer, &order).await? {
        OrderPlacement::Placed(order) => {
            self.metrics.confirmed(items);
            Ok(order)
        }
        OrderPlacement::OutOfStock => {
            self.metrics.rejected(RejectionReason::OutOfStock);
            Err(ApplicationError::Conflict {
                code: "out_of_stock",
                message: "No hay existencias suficientes",
            })
        }
        OrderPlacement::CreditLimit => {
            self.metrics.rejected(RejectionReason::CreditLimit);
            Err(ApplicationError::Conflict {
                code: "credit_limit_exceeded",
                message: "El pedido supera el crédito disponible",
            })
        }
    }
}
```

Composición en `build_app`:

```rust,ignore
let order_metrics = OrderMetrics::new(&wx_api::metrics::meter("orders"));
let (order_router, order_api) =
    orders::router::router(order_repository, signer.clone(), order_metrics);
```

Las métricas de negocio no pasan al dominio: el repositorio devuelve el resultado y el caso de uso registra.

## Pruebas

Activar la feature `test-util` solo en las dependencias de desarrollo:

```toml
[dev-dependencies]
wx-api = { path = "crates/wx-api", default-features = false, features = ["test-util"] }
```

[`metrics::testing::TestMetrics`](crate::metrics::testing::TestMetrics) crea un proveedor local en memoria, sin tocar el global, así que las pruebas se ejecutan en paralelo. Cada métrica nueva se prueba en el caso que la registra **y** en uno que no debe registrarla:

```rust,ignore
use wx_api::metrics::testing::{TestMetrics, attribute};

let metrics = TestMetrics::new();
let cases = UseCases::new(repository, signer, OrderMetrics::new(&metrics.meter()));

cases.place_order(customer, order_without_stock).await.unwrap_err();
let points = metrics.points("orders.rejected");
assert_eq!(points.len(), 1);
assert_eq!(attribute(&points[0].0, "orders.rejection_reason").as_deref(), Some("out_of_stock"));
assert_eq!(metrics.total("orders.items"), 0.0);
```

`points` devuelve un punto por combinación de atributos (suma para contadores, número de observaciones para histogramas) y `total` suma todos.
