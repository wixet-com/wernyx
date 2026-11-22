# Exportación de métricas: OTLP y CloudWatch EMF

Esta guía explica qué ocurre desde que el código registra una métrica hasta que aparece en el backend, y cómo elegir entre los dos exportadores de la feature `otel`. Las variables de configuración y las reglas para crear métricas están en [`guides::metrics`](crate::guides::metrics).

## Resumen

- El código de la aplicación usa siempre la **API** de OpenTelemetry. El exportador se elige al desplegar con `OTEL_METRICS_EXPORTER` (`otlp` u `emf`), sin cambiar código.
- Registrar una medición solo actualiza memoria: no hace E/S ni espera red.
- El envío ocurre aparte: cada `OTEL_METRIC_EXPORT_INTERVAL`, al terminar cada invocación en Lambda y al apagar.
- **OTLP** envía por HTTP a un collector o a cualquier backend compatible. **EMF** escribe líneas JSON en stdout y CloudWatch Logs las convierte en métricas. Solo sirve para CloudWatch y está pensado para Lambda.

## Recorrido de una medición

```text
 código                SDK (memoria)                 lector periódico           exportador       destino
───────────           ─────────────────────         ──────────────────         ──────────       ─────────────────────
counter.add(1, …) ──▶ agrega por métrica y     ──▶  recoge y reinicia    ──▶   otlp ──HTTP──▶  collector / backend
histogram.record(…)   conjunto de atributos         (intervalo, fin de         emf ──stdout─▶  CloudWatch Logs
                      (suma, recuento, mín…)        invocación o apagado)                       └▶ métricas CloudWatch
```

1. **Registro.** `add` o `record` busca el conjunto de atributos de la medición y actualiza sus agregados en memoria: suma de un contador o recuento, suma, mínimo, máximo y buckets de un histograma. No se guarda cada medición individual.
2. **Recogida.** El lector periódico (`PeriodicReader` del SDK) lee los agregados en tres momentos: cada `OTEL_METRIC_EXPORT_INTERVAL` (60 s por defecto), al terminar cada invocación de Lambda y en la parada ordenada. Con temporalidad delta, los reinicia en cada recogida.
3. **Exportación.** El exportador elegido convierte los agregados a su formato y los envía. Un fallo se registra como `WARN` y nunca detiene la API.

Sin la feature `otel` no hay SDK: la API de OpenTelemetry no hace nada y cada registro cuesta unos pocos nanosegundos.

## Temporalidad

Indica qué representa cada valor enviado. Ejemplo: un contador recibe 2 mediciones antes del primer envío y 3 antes del segundo.

| Temporalidad | Primer envío | Segundo envío | El backend… |
|---|---|---|---|
| `cumulative` | 2 | 5 | resta envíos consecutivos de la **misma** serie para obtener el ritmo |
| `delta` | 2 | 3 | suma los valores recibidos, vengan del proceso que vengan |

Cada proceso (contenedor o entorno de Lambda) tiene sus propios contadores y su `service.instance.id`. En Lambda hay muchos entornos de vida corta. Con `cumulative`, cada uno es una serie que empieza en cero; con `delta`, el backend suma sin seguir entornos.

- OTLP: `cumulative` por defecto. Usar `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=delta` si el backend o el collector lo admiten (Datadog, New Relic, Honeycomb, Dynatrace y la mayoría de servicios gestionados). Mantener `cumulative` con Prometheus.
- EMF: siempre `delta`, que es lo que CloudWatch espera: cada documento es lo ocurrido en ese periodo.

Los `UpDownCounter` (peticiones en curso, estado del pool; solo fuera de Lambda) se envían siempre como valor actual, con cualquier temporalidad.

## OTLP

### Cómo sale

El exportador hace un `POST` OTLP/HTTP con protobuf a `OTEL_EXPORTER_OTLP_ENDPOINT` + `/v1/metrics`, o a `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT`. Usa un cliente HTTP bloqueante en un hilo propio, fuera del runtime asíncrono que atiende las peticiones. `OTEL_EXPORTER_OTLP_TIMEOUT` limita cada envío y `OTEL_EXPORTER_OTLP_HEADERS` añade cabeceras como claves de API. El core nunca registra el destino ni las cabeceras.

### En contenedores

Lo habitual es un collector como *sidecar* o *daemonset* en `localhost:4318`. La aplicación envía cada 60 s y el collector agrupa, reintenta y reenvía al backend. Así las credenciales del backend quedan en el collector y no en la aplicación.

### En Lambda

Entre invocaciones Lambda congela el proceso: el intervalo periódico no avanza y un entorno puede destruirse sin aviso. Por eso el core exporta además al terminar cada invocación:

```text
API Gateway ──evento──▶ handler ──respuesta──▶ Runtime API ──▶ cliente
                                                    │
                                                    └─▶ envío de métricas (máx. 2 s) ──▶ siguiente evento
```

- **Después de entregar la respuesta.** El runtime envía la respuesta y después llama al envío. El cliente no espera, pero ese tiempo cuenta en la duración facturada y el entorno no atiende el siguiente evento hasta terminar.
- **Con límite de 2 s.** Si el destino no responde, la invocación termina igualmente con un `WARN` y lo pendiente sale en el siguiente envío. Con un destino caído, cada invocación tarda hasta 2 s más: vigilar ese aviso.
- **Nada pendiente al apagar**, porque cada invocación ya exportó lo suyo.

Destino recomendado: una capa de collector en la propia función (ADOT o la de opentelemetry-lambda) escuchando en `http://localhost:4318`. Cada envío tarda alrededor de 1 ms. A cambio, la capa añade arranque en frío y memoria. Enviar directamente al backend por red funciona, pero cada invocación paga la latencia de red.

## CloudWatch EMF

### Cómo sale

El exportador EMF escribe en stdout una línea JSON (un *documento*) por cada conjunto de dimensiones con datos. Lambda entrega stdout a CloudWatch Logs, que reconoce el bloque `_aws`, extrae las métricas y las publica en CloudWatch con un pequeño retraso. No hay red ni collector, y escribir en stdout no puede quedarse esperando a un destino caído.

Fuera de Lambda, stdout no basta: hace falta el agente de CloudWatch para que se extraigan las métricas, y AWS recomienda OTLP en contenedores.

### Un documento comentado

Documento real tras una petición `GET /users` respondida con `422`, con `OTEL_SERVICE_NAME=prueba-axum`:

```json
{
  "_aws": {
    "Timestamp": 1795340804663,
    "CloudWatchMetrics": [{
      "Namespace": "prueba-axum",
      "Dimensions": [["http.request.method", "http.response.status_code", "http.route", "url.scheme"]],
      "Metrics": [{ "Name": "http.server.request.duration", "Unit": "Seconds" }]
    }]
  },
  "http.request.method": "GET",
  "http.response.status_code": "422",
  "http.route": "/users",
  "url.scheme": "http",
  "http.server.request.duration": { "Count": 1, "Sum": 0.00031203, "Min": 0.00031203, "Max": 0.00031203 },
  "service.name": "prueba-axum",
  "service.instance.id": "772c96ae-2a93-4f88-8fdf-8f8a6559dc67",
  "cloud.provider": "aws",
  "cloud.platform": "aws_lambda",
  "faas.name": "prueba_axum",
  "faas.version": "1",
  "faas.max_memory": "4294967296"
}
```

- `_aws` dice a CloudWatch qué extraer: en el namespace `prueba-axum`, la métrica `http.server.request.duration` en segundos, con esas cuatro dimensiones.
- Las dimensiones son los atributos de la métrica. Sus valores están en la raíz del documento, siempre como texto.
- El valor de la métrica está en la raíz con su nombre. Un histograma es un conjunto estadístico: CloudWatch calcula media, mínimo, máximo, suma y recuento por periodo, pero no percentiles.
- El resto de campos (`service.instance.id`, `faas.*`, `cloud.*`) son atributos del recurso. CloudWatch no los convierte en métricas, pero se pueden consultar con Logs Insights.

### Reglas de conversión

| Dato OpenTelemetry | En EMF |
|---|---|
| Contador, `UpDownCounter`, gauge | Un número |
| Histograma | `{ "Count", "Sum", "Min", "Max" }`, como el exportador `awsemf` del collector de AWS |
| Atributos de la métrica | Dimensiones, ordenadas por clave; valores como texto |
| Atributos del recurso | Campos del documento, nunca dimensiones. Se omiten los `telemetry.sdk.*` |
| Unidad UCUM | `s` → `Seconds`, `ms` → `Milliseconds`, `us` → `Microseconds`, `By` → `Bytes`, `%` → `Percent`, `{…}` → `Count`; el resto, sin unidad |
| Varias métricas con las mismas dimensiones | Un solo documento, hasta 100 métricas |

CloudWatch descarta el documento entero si una dimensión está vacía, no es ASCII imprimible, supera 1024 caracteres o hay más de 30. También si un valor es NaN o infinito. El exportador descarta solo esos puntos y registra un `WARN` con el nombre de la métrica, sin valores. Las [convenciones fijas](crate::guides::metrics) (enums con valores ASCII) lo evitan.

### Consultar los datos

- **Métricas:** CloudWatch → Metrics → namespace `OTEL_SERVICE_NAME` → el conjunto de dimensiones. Para un contador de negocio, la estadística `Sum` por periodo da el número de hechos.
- **Logs Insights**, sobre el grupo de logs de la función. Los nombres con puntos van entre comillas invertidas:

```text
filter ispresent(`users.provisioned`)
| stats sum(`users.provisioned`) by bin(5m), `faas.instance`
```

## Elegir exportador

| | `otlp` | `emf` |
|---|---|---|
| Destinos | Cualquiera con OTLP: Grafana, Datadog, Honeycomb, New Relic, Prometheus mediante collector, CloudWatch mediante collector | Solo CloudWatch |
| Dónde funciona | Contenedores y Lambda | Lambda. En contenedores necesita el agente de CloudWatch |
| Coste por invocación en Lambda | ~1 ms con capa local; latencia de red si va directo | Decenas de microsegundos: escribir en stdout |
| Piezas extra en Lambda | Capa del collector (arranque en frío, memoria) | Ninguna |
| Destino caído | Hasta 2 s más por invocación, con `WARN` | No aplica |
| Histogramas | Completos, con buckets y percentiles | Conjunto estadístico, sin percentiles |
| Credenciales del backend | En el collector, o en `OTEL_EXPORTER_OTLP_HEADERS` | Las de la propia función (permiso de escribir logs) |

Recomendación:

- **Destino CloudWatch y despliegue en Lambda:** `emf`.
- **Otro backend, varios a la vez o contenedores:** `otlp` con un collector.

Cambiar de uno a otro solo requiere cambiar las variables de entorno.

### Coste en CloudWatch

CloudWatch factura cada **combinación distinta de dimensiones** como una métrica personalizada al mes, independientemente del tráfico. Con EMF se paga además la ingesta de logs. Llegar a CloudWatch por el collector (exportador `awsemf`) genera las mismas métricas facturadas, más el coste de la capa. Precios en la [página de CloudWatch](https://aws.amazon.com/cloudwatch/pricing/).

Para estimar:

- **Series.** Suma, por métrica, de las combinaciones de atributos que aparecen. `http.server.request.duration` tiene una por cada combinación observada de ruta × método × código de estado; una métrica de negocio, una por valor de sus enums. Suele ser la parte principal de la factura.
- **Logs.** Unos 700 bytes por documento. En Lambda, el core solo exporta la duración HTTP: una petición escribe normalmente un documento, más uno por cada conjunto de dimensiones de negocio que haya registrado. Son alrededor de 0,7 GB por millón de invocaciones. Fuera de Lambda se añaden las métricas de estado en cada intervalo, no en cada petición.

Los atributos de recurso nunca son dimensiones: `service.instance.id` y `faas.instance` cambian con cada entorno de Lambda y multiplicarían las métricas facturadas. Si se envía a CloudWatch por el collector, mantener desactivado `resource_to_telemetry_conversion` en su exportador `awsemf` por el mismo motivo.

## Impacto en rendimiento

Medido en compilación *release* en una máquina de desarrollo; la CPU de Lambda es más lenta, así que conviene multiplicar por un factor pequeño:

| Qué | Coste |
|---|---|
| Métricas HTTP de una petición (3 operaciones de instrumento) | ~0,5 µs con `otel`; unos nanosegundos sin la feature |
| Envío EMF al terminar una invocación | Decenas de µs (~50–60 µs medidos con 5 documentos; normalmente se escribe 1) |
| Envío OTLP a un collector local | ~1 ms |
| Crear el exportador OTLP al arrancar (cliente HTTP y TLS) | ~5 ms, una vez por entorno; con EMF no se crea |
| Binario *stripped* del ejemplo para Lambda | 8,9 MB sin `otel`, 14,0 MB con `otel`. De los ~5 MB añadidos, ~1 MB es el SDK con EMF y ~4 MB el cliente OTLP (HTTP, TLS, protobuf) |

El registro y la exportación no bloquean las peticiones: el registro solo toca memoria, y el envío se hace en un hilo aparte (o, en Lambda, después de responder). El coste relevante es el envío por invocación en Lambda. Con OTLP, además, la capa del collector.

## Probar en local

Ejecutar la función con un emulador de Lambda, por ejemplo `cargo lambda watch` (receta completa en el README del repositorio):

- **OTLP:** arrancar un collector en `localhost:4318`, por ejemplo la imagen `otel/opentelemetry-collector` con su exportador `debug`. Cada invocación debe producir un envío justo después de la respuesta, sin esperar a `OTEL_METRIC_EXPORT_INTERVAL`.
- **EMF:** `OTEL_METRICS_EXPORTER=emf`, sin collector. Tras cada respuesta aparecen en la salida líneas JSON con `"_aws"` como la del ejemplo anterior.

## Problemas frecuentes

| Síntoma | Causa probable |
|---|---|
| El arranque falla con `OTEL_METRICS_EXPORTER` | Valor distinto de `otlp` o `emf`. Para no exportar, usar `OTEL_SDK_DISABLED=true` |
| El arranque falla con «namespace» | Con `emf`, `OTEL_SERVICE_NAME` debe ser ASCII imprimible de hasta 255 caracteres |
| `WARN` «no terminó a tiempo» en Lambda | El destino OTLP no responde en 2 s: revisar la capa o el endpoint |
| Las líneas EMF están en los logs pero no hay métricas | Fuera de Lambda falta el agente de CloudWatch. En Lambda, buscar un `WARN` del exportador por dimensiones no admitidas |
| Saltos o reinicios en series acumulativas | Varios procesos sin `service.instance.id` propio. El core lo añade; no sobrescribirlo con un valor fijo en `OTEL_RESOURCE_ATTRIBUTES` |
| Factura de CloudWatch mayor de lo esperado | Demasiadas combinaciones de dimensiones: revisar atributos con muchos valores posibles o un collector con `resource_to_telemetry_conversion` activado |
