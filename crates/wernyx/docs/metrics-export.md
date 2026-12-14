# Metrics export: OTLP and CloudWatch EMF

This guide explains what happens from the moment the code records a metric until it appears in the backend, and how to choose between the two exporters of the `otel` feature. The configuration variables and the rules for creating metrics are in [`guides::metrics`](crate::guides::metrics).

## Summary

- Application code always uses the OpenTelemetry **API**. The exporter is chosen at deployment with `OTEL_METRICS_EXPORTER` (`otlp` or `emf`), without changing code.
- Recording a measurement only updates memory: it does no I/O and does not wait on the network.
- Sending happens separately: every `OTEL_METRIC_EXPORT_INTERVAL`, at the end of each invocation in Lambda and at shutdown.
- **OTLP** sends over HTTP to a collector or to any compatible backend. **EMF** writes JSON lines to stdout and CloudWatch Logs turns them into metrics. It only works with CloudWatch and is intended for Lambda.

## Path of a measurement

```text
 code                  SDK (memory)                  periodic reader            exporter         destination
───────────           ─────────────────────         ──────────────────         ──────────       ─────────────────────
counter.add(1, …) ──▶ aggregates per metric and ──▶  collects and resets  ──▶   otlp ──HTTP──▶  collector / backend
histogram.record(…)   attribute set                 (interval, end of          emf ──stdout─▶  CloudWatch Logs
                      (sum, count, min…)            invocation or shutdown)                     └▶ CloudWatch metrics
```

1. **Recording.** `add` or `record` looks up the measurement's attribute set and updates its in-memory aggregates: the sum of a counter, or the count, sum, minimum, maximum and buckets of a histogram. Individual measurements are not stored.
2. **Collection.** The periodic reader (the SDK's `PeriodicReader`) reads the aggregates at three moments: every `OTEL_METRIC_EXPORT_INTERVAL` (60 s by default), at the end of each Lambda invocation and during graceful shutdown. With delta temporality, it resets them on every collection.
3. **Export.** The selected exporter converts the aggregates to its format and sends them. A failure is logged as `WARN` and never stops the API.

Without the `otel` feature there is no SDK: the OpenTelemetry API does nothing and each recording costs a few nanoseconds.

## Temporality

It states what each sent value represents. Example: a counter receives 2 measurements before the first export and 3 before the second.

| Temporality | First export | Second export | The backend… |
|---|---|---|---|
| `cumulative` | 2 | 5 | subtracts consecutive exports of the **same** series to get the rate |
| `delta` | 2 | 3 | sums the received values, whichever process they come from |

Each process (container or Lambda environment) has its own counters and its own `service.instance.id`. Lambda has many short-lived environments. With `cumulative`, each one is a series that starts at zero; with `delta`, the backend sums without tracking environments.

- OTLP: `cumulative` by default. Use `OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE=delta` if the backend or collector supports it (Datadog, New Relic, Honeycomb, Dynatrace and most managed services). Keep `cumulative` with Prometheus.
- EMF: always `delta`, which is what CloudWatch expects: each document is what happened in that period.

`UpDownCounter`s (in-flight requests, pool state; only outside Lambda) are always sent as the current value, with any temporality.

## OTLP

### How it is sent

The exporter makes an OTLP/HTTP `POST` with protobuf to `OTEL_EXPORTER_OTLP_ENDPOINT` + `/v1/metrics`, or to `OTEL_EXPORTER_OTLP_METRICS_ENDPOINT`. It uses a blocking HTTP client on its own thread, outside the async runtime that serves requests. `OTEL_EXPORTER_OTLP_TIMEOUT` limits each export and `OTEL_EXPORTER_OTLP_HEADERS` adds headers such as API keys. The core never logs the destination or the headers.

### In containers

The usual setup is a collector as a *sidecar* or *daemonset* on `localhost:4318`. The application sends every 60 s and the collector batches, retries and forwards to the backend. This way the backend credentials stay in the collector and not in the application.

### In Lambda

Between invocations Lambda freezes the process: the periodic interval does not advance and an environment can be destroyed without notice. That is why the core also exports at the end of each invocation:

```text
API Gateway ──event──▶ handler ──response──▶ Runtime API ──▶ client
                                                  │
                                                  └─▶ metrics export (max. 2 s) ──▶ next event
```

- **After delivering the response.** The runtime sends the response and then calls the export. The client does not wait, but that time counts towards the billed duration and the environment does not serve the next event until it finishes.
- **With a 2 s limit.** If the destination does not respond, the invocation ends anyway with a `WARN` and anything pending goes out in the next export. With a destination down, each invocation takes up to 2 s longer: watch for that warning.
- **Nothing pending at shutdown**, because each invocation already exported its own data.

Recommended destination: a collector layer in the function itself (ADOT or the opentelemetry-lambda one) listening on `http://localhost:4318`. Each export takes about 1 ms. In exchange, the layer adds cold start time and memory. Sending directly to the backend over the network works, but each invocation pays the network latency.

## CloudWatch EMF

### How it is sent

The EMF exporter writes to stdout one JSON line (a *document*) per dimension set with data. Lambda delivers stdout to CloudWatch Logs, which recognizes the `_aws` block, extracts the metrics and publishes them to CloudWatch with a small delay. There is no network or collector, and writing to stdout cannot get stuck waiting on a destination that is down.

Outside Lambda, stdout is not enough: the CloudWatch agent is needed to extract the metrics, and AWS recommends OTLP in containers.

### An annotated document

Real document after a `GET /users` request answered with `422`, with `OTEL_SERVICE_NAME=example-axum`:

```json
{
  "_aws": {
    "Timestamp": 1795340804663,
    "CloudWatchMetrics": [{
      "Namespace": "example-axum",
      "Dimensions": [["http.request.method", "http.response.status_code", "http.route", "url.scheme"]],
      "Metrics": [{ "Name": "http.server.request.duration", "Unit": "Seconds" }]
    }]
  },
  "http.request.method": "GET",
  "http.response.status_code": "422",
  "http.route": "/users",
  "url.scheme": "http",
  "http.server.request.duration": { "Count": 1, "Sum": 0.00031203, "Min": 0.00031203, "Max": 0.00031203 },
  "service.name": "example-axum",
  "service.instance.id": "772c96ae-2a93-4f88-8fdf-8f8a6559dc67",
  "cloud.provider": "aws",
  "cloud.platform": "aws_lambda",
  "faas.name": "example_axum",
  "faas.version": "1",
  "faas.max_memory": "4294967296"
}
```

- `_aws` tells CloudWatch what to extract: in the `example-axum` namespace, the `http.server.request.duration` metric in seconds, with those four dimensions.
- The dimensions are the metric's attributes. Their values are at the root of the document, always as text.
- The metric value is at the root under its name. A histogram is a statistic set: CloudWatch computes average, minimum, maximum, sum and count per period, but not percentiles.
- The remaining fields (`service.instance.id`, `faas.*`, `cloud.*`) are resource attributes. CloudWatch does not turn them into metrics, but they can be queried with Logs Insights.

### Conversion rules

| OpenTelemetry data | In EMF |
|---|---|
| Counter, `UpDownCounter`, gauge | A number |
| Histogram | `{ "Count", "Sum", "Min", "Max" }`, like the `awsemf` exporter of the AWS collector |
| Metric attributes | Dimensions, sorted by key; values as text |
| Resource attributes | Document fields, never dimensions. `telemetry.sdk.*` are omitted |
| UCUM unit | `s` → `Seconds`, `ms` → `Milliseconds`, `us` → `Microseconds`, `By` → `Bytes`, `%` → `Percent`, `{…}` → `Count`; anything else, no unit |
| Several metrics with the same dimensions | A single document, up to 100 metrics |

CloudWatch discards the whole document if a dimension is empty, is not printable ASCII, exceeds 1024 characters or there are more than 30. Also if a value is NaN or infinite. The exporter discards only those points and logs a `WARN` with the metric name, without values. The [fixed conventions](crate::guides::metrics) (enums with ASCII values) prevent this.

### Querying the data

- **Metrics:** CloudWatch → Metrics → namespace `OTEL_SERVICE_NAME` → the dimension set. For a business counter, the `Sum` statistic per period gives the number of facts.
- **Logs Insights**, over the function's log group. Names with dots go between backticks:

```text
filter ispresent(`users.provisioned`)
| stats sum(`users.provisioned`) by bin(5m), `faas.instance`
```

## Choosing an exporter

| | `otlp` | `emf` |
|---|---|---|
| Destinations | Anything with OTLP: Grafana, Datadog, Honeycomb, New Relic, Prometheus through a collector, CloudWatch through a collector | CloudWatch only |
| Where it works | Containers and Lambda | Lambda. In containers it needs the CloudWatch agent |
| Cost per invocation in Lambda | ~1 ms with a local layer; network latency if sent directly | Tens of microseconds: writing to stdout |
| Extra pieces in Lambda | Collector layer (cold start, memory) | None |
| Destination down | Up to 2 s more per invocation, with `WARN` | Not applicable |
| Histograms | Complete, with buckets and percentiles | Statistic set, without percentiles |
| Backend credentials | In the collector, or in `OTEL_EXPORTER_OTLP_HEADERS` | The function's own (permission to write logs) |

Recommendation:

- **CloudWatch as the destination and Lambda deployment:** `emf`.
- **Another backend, several at once, or containers:** `otlp` with a collector.

Switching from one to the other only requires changing the environment variables.

### CloudWatch cost

CloudWatch bills each **distinct combination of dimensions** as one custom metric per month, regardless of traffic. With EMF, log ingestion is paid as well. Reaching CloudWatch through the collector (`awsemf` exporter) produces the same billed metrics, plus the cost of the layer. Prices on the [CloudWatch page](https://aws.amazon.com/cloudwatch/pricing/).

To estimate:

- **Series.** The sum, per metric, of the attribute combinations that appear. `http.server.request.duration` has one for each observed combination of route × method × status code; a business metric, one per value of its enums. This is usually the main part of the bill.
- **Logs.** About 700 bytes per document. In Lambda, the core only exports the HTTP duration: a request normally writes one document, plus one for each business dimension set it recorded. That is about 0.7 GB per million invocations. Outside Lambda, state metrics are added on every interval, not on every request.

Resource attributes are never dimensions: `service.instance.id` and `faas.instance` change with each Lambda environment and would multiply the billed metrics. If sending to CloudWatch through the collector, keep `resource_to_telemetry_conversion` disabled in its `awsemf` exporter for the same reason.

## Performance impact

Measured with a *release* build on a development machine; Lambda CPUs are slower, so multiply by a small factor:

| What | Cost |
|---|---|
| HTTP metrics for one request (3 instrument operations) | ~0.5 µs with `otel`; a few nanoseconds without the feature |
| EMF export at the end of an invocation | Tens of µs (~50–60 µs measured with 5 documents; normally 1 is written) |
| OTLP export to a local collector | ~1 ms |
| Creating the OTLP exporter at startup (HTTP client and TLS) | ~5 ms, once per environment; not created with EMF |
| *Stripped* binary of the reference application built for Lambda | 8.9 MB without `otel`, 14.0 MB with `otel`. Of the ~5 MB added, ~1 MB is the SDK with EMF and ~4 MB the OTLP client (HTTP, TLS, protobuf) |

Recording and export do not block requests: recording only touches memory, and sending happens on a separate thread (or, in Lambda, after responding). The relevant cost is the per-invocation export in Lambda. With OTLP, also the collector layer.

## Testing locally

Run the function with a Lambda emulator, for example `cargo lambda watch` (full recipe in `reference/backend/docs/operations.md` of [`wernyx-starter`](https://github.com/wixet-com/wernyx-starter)):

- **OTLP:** start a collector on `localhost:4318`, for example the `otel/opentelemetry-collector` image with its `debug` exporter. Each invocation should produce an export right after the response, without waiting for `OTEL_METRIC_EXPORT_INTERVAL`.
- **EMF:** `OTEL_METRICS_EXPORTER=emf`, without a collector. After each response, JSON lines with `"_aws"` like the one in the previous example appear in the output.

## Common problems

| Symptom | Probable cause |
|---|---|
| Startup fails with `OTEL_METRICS_EXPORTER` | A value other than `otlp` or `emf`. To disable export, use `OTEL_SDK_DISABLED=true` |
| Startup fails with "namespace" | With `emf`, `OTEL_SERVICE_NAME` must be printable ASCII of up to 255 characters |
| `WARN` "did not finish in time" in Lambda | The OTLP destination does not respond within 2 s: check the layer or the endpoint |
| EMF lines are in the logs but there are no metrics | Outside Lambda the CloudWatch agent is missing. In Lambda, look for an exporter `WARN` about unsupported dimensions |
| Jumps or resets in cumulative series | Several processes without their own `service.instance.id`. The core adds it; do not overwrite it with a fixed value in `OTEL_RESOURCE_ATTRIBUTES` |
| CloudWatch bill higher than expected | Too many dimension combinations: review attributes with many possible values or a collector with `resource_to_telemetry_conversion` enabled |
