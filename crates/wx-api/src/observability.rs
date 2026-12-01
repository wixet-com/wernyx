//! Trazas estructuradas, identificador de petición, límite de tiempo y captura de pánicos.
//!
//! Las trazas registran método, ruta, estado, latencia, identificador de petición y UUID
//! local del usuario hidratado. Nunca registran cabeceras, query string ni cuerpos: pueden
//! contener credenciales, cursores o datos personales.

use std::{any::Any, time::Duration};

use axum::{
    Router,
    extract::{MatchedPath, Request, State},
    http::{HeaderName, HeaderValue},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use opentelemetry::metrics::Meter;
use tower_http::{
    catch_panic::CatchPanicLayer,
    cors::{AllowOrigin, CorsLayer},
    trace::{DefaultOnFailure, DefaultOnResponse, TraceLayer},
};
use tracing::{Level, field};
use tracing_subscriber::{EnvFilter, filter::LevelFilter};

use crate::{
    components::TracingLayer,
    configuration::{HttpConfiguration, LogFormat, LoggingConfiguration},
    error::ConfigError,
    http::{ApiError, internal_error_response},
    metrics::{HttpMetrics, record_http},
};

/// Cabecera que transporta el identificador de correlación de cada petición.
pub const REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

const MAX_REQUEST_ID_LENGTH: usize = 128;

/// Identificador de correlación disponible en las extensiones de la petición.
///
/// Se reutiliza el valor de `x-request-id` recibido si es corto y seguro; si no, se genera
/// uno nuevo. Sirve para correlacionar trazas, no identifica ni autentica al cliente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestId(String);

impl RequestId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_valid_request_id(value: &str) -> bool {
    (1..=MAX_REQUEST_ID_LENGTH).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

/// Instala el subscriber global con los logs del core y las capas de la aplicación. Si la
/// aplicación ya instaló uno propio, se respeta y `extra_layers` no se usan.
pub(crate) fn init_tracing(
    config: &LoggingConfiguration,
    extra_layers: Vec<TracingLayer>,
) -> Result<(), ConfigError> {
    let builder = EnvFilter::builder().with_default_directive(LevelFilter::INFO.into());
    let filter = match config.filter.as_deref() {
        // No incluir las directivas recibidas ni el error del parser en el mensaje.
        Some(directives) => builder
            .parse(directives)
            .map_err(|_| ConfigError::of("RUST_LOG", "RUST_LOG contiene directivas inválidas"))?,
        None => builder.parse_lossy(""),
    };
    let ansi = std::io::IsTerminal::is_terminal(&std::io::stdout());
    let subscriber = build_subscriber(config.format, filter, std::io::stdout, ansi, extra_layers);
    if tracing::subscriber::set_global_default(subscriber).is_ok() {
        install_panic_hook();
    }
    Ok(())
}

/// Registro → capas de la aplicación → filtro de `RUST_LOG` → logs. El `EnvFilter` actúa
/// como filtro global: ninguna capa recibe lo que `RUST_LOG` descarta.
fn build_subscriber<W>(
    format: LogFormat,
    filter: EnvFilter,
    writer: W,
    ansi: bool,
    extra_layers: Vec<TracingLayer>,
) -> Box<dyn tracing::Subscriber + Send + Sync>
where
    W: for<'writer> tracing_subscriber::fmt::MakeWriter<'writer> + Send + Sync + 'static,
{
    use tracing_subscriber::layer::SubscriberExt;

    // Una lista vacía de capas declara `Interest::never` para todos los callsites y apagaría
    // también los logs: solo se añade si la aplicación aportó alguna.
    let extra_layers = (!extra_layers.is_empty()).then_some(extra_layers);
    let base = tracing_subscriber::registry()
        .with(extra_layers)
        .with(filter);
    let logs = tracing_subscriber::fmt::layer().with_writer(writer);
    match format {
        LogFormat::Json => Box::new(
            base.with(
                logs.json()
                    .flatten_event(true)
                    .with_current_span(true)
                    .with_span_list(false),
            ),
        ),
        LogFormat::Text => Box::new(base.with(logs.with_ansi(ansi))),
    }
}

/// Registra los pánicos (incluidos los de tareas en segundo plano) como eventos estructurados.
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let location = info
            .location()
            .map(|location| format!("{}:{}", location.file(), location.line()));
        tracing::error!(
            panic = panic_message(info.payload()),
            location = location.as_deref().unwrap_or("desconocida"),
            "Pánico"
        );
    }));
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("sin mensaje")
}

/// Aplica las capas comunes a todas las rutas registradas hasta este momento.
///
/// Orden de fuera hacia dentro: CORS → identificador de petición → métricas → traza →
/// captura de pánicos → límite de tiempo → rutas. Así las métricas y la traza registran
/// también los 500 por pánico y los rechazos por tiempo, todas las respuestas llevan
/// `x-request-id` y las cabeceras CORS, y los preflight se responden sin llegar a la API.
pub(crate) fn apply_layers(router: Router, config: &HttpConfiguration, meter: &Meter) -> Router {
    let router = router
        .layer(middleware::from_fn_with_state(
            config.request_timeout,
            enforce_timeout,
        ))
        .layer(CatchPanicLayer::custom(|_payload: Box<dyn Any + Send>| {
            // El hook de pánico ya registró el detalle; aquí solo se responde.
            internal_error_response()
        }))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(make_span)
                .on_response(
                    DefaultOnResponse::new()
                        .level(Level::INFO)
                        .latency_unit(tower_http::LatencyUnit::Millis),
                )
                .on_failure(
                    DefaultOnFailure::new()
                        .level(Level::ERROR)
                        .latency_unit(tower_http::LatencyUnit::Millis),
                ),
        )
        .layer(middleware::from_fn_with_state(
            HttpMetrics::new(meter, config.state_metrics),
            record_http,
        ))
        .layer(middleware::from_fn(assign_request_id));
    match &config.cors_origins {
        Some(origins) => router.layer(cors_layer(origins)),
        None => router,
    }
}

/// Política CORS para clientes de navegador con token Bearer.
///
/// Sin credenciales de navegador (`Access-Control-Allow-Credentials`): la autenticación va
/// en `Authorization`, no en cookies. Los métodos y cabeceras son los que usa la API.
fn cors_layer(origins: &[HeaderValue]) -> CorsLayer {
    use axum::http::{Method, header};
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins.iter().cloned()))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            REQUEST_ID_HEADER,
            // Cabeceras de MCP (Streamable HTTP) para clientes de navegador.
            HeaderName::from_static("mcp-protocol-version"),
            HeaderName::from_static("mcp-method"),
            HeaderName::from_static("mcp-name"),
        ])
        // `WWW-Authenticate` indica a un cliente MCP dónde obtener el token.
        .expose_headers([REQUEST_ID_HEADER, header::WWW_AUTHENTICATE])
        .max_age(Duration::from_secs(600))
}

fn make_span(request: &Request) -> tracing::Span {
    let request_id = request
        .extensions()
        .get::<RequestId>()
        .map_or("-", RequestId::as_str);
    // La plantilla de ruta tiene cardinalidad baja; la ruta concreta ayuda a depurar.
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("-", MatchedPath::as_str);
    tracing::info_span!(
        "http_request",
        method = %request.method(),
        route,
        path = request.uri().path(),
        request_id,
        user_id = field::Empty,
    )
}

async fn assign_request_id(mut request: Request, next: Next) -> Response {
    let received = request
        .headers()
        .get(&REQUEST_ID_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| is_valid_request_id(value))
        .map(str::to_owned);
    let id = received.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    // Ambos orígenes son ASCII visible validado; la conversión no puede fallar.
    let header = HeaderValue::from_str(&id).ok();
    if let Some(header) = &header {
        request
            .headers_mut()
            .insert(REQUEST_ID_HEADER, header.clone());
    }
    request.extensions_mut().insert(RequestId(id));
    let mut response = next.run(request).await;
    if let Some(header) = header {
        response.headers_mut().insert(REQUEST_ID_HEADER, header);
    }
    response
}

async fn enforce_timeout(State(limit): State<Duration>, request: Request, next: Next) -> Response {
    match tokio::time::timeout(limit, next.run(request)).await {
        Ok(response) => response,
        Err(_) => {
            tracing::warn!(
                timeout_ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX),
                "La petición superó el tiempo máximo"
            );
            ApiError::RequestTimeout.into_response()
        }
    }
}

/// Anota el UUID local del usuario hidratado en la traza de la petición en curso.
pub(crate) fn record_user_id(id: uuid::Uuid) {
    tracing::Span::current().record("user_id", field::display(id));
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::StatusCode, routing::get};
    use tower::ServiceExt;

    use super::*;

    fn routes() -> Router {
        Router::new()
            .route("/ok", get(|| async { "ok" }))
            .route(
                "/slow",
                get(|| async {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    "late"
                }),
            )
            .route(
                "/panic",
                get(|| async {
                    if true {
                        panic!("fallo de prueba");
                    }
                    "unreachable"
                }),
            )
    }

    fn router(timeout: Duration) -> Router {
        router_with(&HttpConfiguration {
            request_timeout: timeout,
            cors_origins: None,
            ..HttpConfiguration::default()
        })
    }

    fn router_with(config: &HttpConfiguration) -> Router {
        apply_layers(
            routes(),
            config,
            &opentelemetry::global::meter(crate::metrics::METER_NAME),
        )
    }

    fn cors_router(timeout: Duration) -> Router {
        router_with(&HttpConfiguration {
            request_timeout: timeout,
            cors_origins: Some(vec![HeaderValue::from_static("https://app.example.com")]),
            ..HttpConfiguration::default()
        })
    }

    fn cors_request(method: &str, uri: &str, origin: &str) -> axum::http::request::Builder {
        axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("origin", origin)
    }

    #[tokio::test]
    async fn cors_preflight_allows_configured_origin_without_reaching_routes() {
        let response = send(
            cors_router(Duration::from_secs(5)),
            cors_request("OPTIONS", "/ok", "https://app.example.com")
                .header("access-control-request-method", "DELETE")
                .header(
                    "access-control-request-headers",
                    "authorization,content-type",
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(
            headers["access-control-allow-origin"],
            "https://app.example.com"
        );
        let methods = headers["access-control-allow-methods"].to_str().unwrap();
        assert!(methods.contains("DELETE"));
        let allowed = headers["access-control-allow-headers"].to_str().unwrap();
        assert!(allowed.contains("authorization") && allowed.contains("content-type"));
        assert_eq!(headers["access-control-max-age"], "600");
        assert!(headers.get("access-control-allow-credentials").is_none());
    }

    #[tokio::test]
    async fn cors_ignores_unlisted_origins() {
        for request in [
            cors_request("OPTIONS", "/ok", "https://evil.example.com")
                .header("access-control-request-method", "GET"),
            cors_request("GET", "/ok", "https://evil.example.com"),
        ] {
            let response = send(
                cors_router(Duration::from_secs(5)),
                request.body(Body::empty()).unwrap(),
            )
            .await;
            assert!(
                response
                    .headers()
                    .get("access-control-allow-origin")
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn cors_headers_reach_successful_and_error_responses() {
        let response = send(
            cors_router(Duration::from_secs(5)),
            cors_request("GET", "/ok", "https://app.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(
            headers["access-control-allow-origin"],
            "https://app.example.com"
        );
        assert_eq!(
            headers["access-control-expose-headers"],
            "x-request-id,www-authenticate"
        );
        assert!(headers["vary"].to_str().unwrap().contains("origin"));

        let response = send(
            cors_router(Duration::from_secs(5)),
            cors_request("GET", "/panic", "https://app.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            response.headers()["access-control-allow-origin"],
            "https://app.example.com"
        );
    }

    #[tokio::test]
    async fn cors_is_disabled_without_configuration() {
        let response = send(
            router(Duration::from_secs(5)),
            cors_request("GET", "/ok", "https://app.example.com")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );
    }

    async fn send(router: Router, request: axum::http::Request<Body>) -> Response {
        router.oneshot(request).await.unwrap()
    }

    async fn body_json(response: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn generates_request_id_when_absent() {
        let response = send(
            router(Duration::from_secs(5)),
            axum::http::Request::get("/ok").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let id = response.headers()[&REQUEST_ID_HEADER].to_str().unwrap();
        assert!(uuid::Uuid::parse_str(id).is_ok());
    }

    #[tokio::test]
    async fn propagates_valid_request_id_and_replaces_unsafe_ones() {
        let response = send(
            router(Duration::from_secs(5)),
            axum::http::Request::get("/ok")
                .header(&REQUEST_ID_HEADER, "gw-123.abc:def_9")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.headers()[&REQUEST_ID_HEADER], "gw-123.abc:def_9");

        for unsafe_id in [
            "con espacios",
            "a\"b",
            &"x".repeat(MAX_REQUEST_ID_LENGTH + 1),
        ] {
            let response = send(
                router(Duration::from_secs(5)),
                axum::http::Request::get("/ok")
                    .header(&REQUEST_ID_HEADER, unsafe_id)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            let id = response.headers()[&REQUEST_ID_HEADER].to_str().unwrap();
            assert!(uuid::Uuid::parse_str(id).is_ok(), "{unsafe_id}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slow_requests_get_json_timeout_error() {
        let response = send(
            router(Duration::from_secs(1)),
            axum::http::Request::get("/slow")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(response.headers().contains_key(&REQUEST_ID_HEADER));
        assert_eq!(body_json(response).await["code"], "request_timeout");
    }

    #[tokio::test]
    async fn panics_become_generic_internal_errors() {
        let response = send(
            router(Duration::from_secs(5)),
            axum::http::Request::get("/panic")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(response.headers().contains_key(&REQUEST_ID_HEADER));
        let body = body_json(response).await;
        assert_eq!(body["code"], "internal_error");
        assert!(!body.to_string().contains("fallo de prueba"));
    }

    /// Escritor en memoria para inspeccionar los logs que produciría producción.
    #[derive(Clone, Default)]
    struct CapturedLogs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLogs {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'writer> tracing_subscriber::fmt::MakeWriter<'writer> for CapturedLogs {
        type Writer = Self;

        fn make_writer(&'writer self) -> Self::Writer {
            self.clone()
        }
    }

    /// Cuenta los eventos por nivel que recibe.
    #[derive(Clone, Default)]
    struct CountingLayer(std::sync::Arc<std::sync::Mutex<Vec<Level>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CountingLayer {
        fn on_event(
            &self,
            event: &tracing::Event<'_>,
            _: tracing_subscriber::layer::Context<'_, S>,
        ) {
            self.0.lock().unwrap().push(*event.metadata().level());
        }
    }

    #[test]
    fn application_layers_receive_events_filtered_by_rust_log_alongside_core_logs() {
        use tracing_subscriber::{Layer, filter::LevelFilter};

        let logs = CapturedLogs::default();
        let all = CountingLayer::default();
        let errors = CountingLayer::default();
        let subscriber = build_subscriber(
            LogFormat::Json,
            EnvFilter::new("warn"),
            logs.clone(),
            false,
            vec![
                Box::new(all.clone()),
                Box::new(errors.clone().with_filter(LevelFilter::ERROR)),
            ],
        );
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("descartado por RUST_LOG");
            tracing::warn!("aviso");
            tracing::error!("error");
        });

        assert_eq!(*all.0.lock().unwrap(), [Level::WARN, Level::ERROR]);
        assert_eq!(*errors.0.lock().unwrap(), [Level::ERROR]);
        let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert_eq!(
            output.lines().count(),
            2,
            "los logs del core siguen: {output}"
        );
        assert!(!output.contains("descartado"));
    }

    #[test]
    fn a_filtered_application_layer_does_not_hide_core_logs() {
        use tracing_subscriber::{Layer, filter::LevelFilter};

        for extra in [0, 1] {
            let logs = CapturedLogs::default();
            let errors = CountingLayer::default();
            let layers: Vec<TracingLayer> = match extra {
                0 => Vec::new(),
                _ => vec![Box::new(errors.clone().with_filter(LevelFilter::ERROR))],
            };
            let subscriber = build_subscriber(
                LogFormat::Text,
                EnvFilter::new("info"),
                logs.clone(),
                false,
                layers,
            );
            tracing::subscriber::with_default(subscriber, || {
                tracing::info!("informativo");
                tracing::error!("error");
            });
            let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
            assert_eq!(output.lines().count(), 2, "con {extra} capas: {output}");
            assert_eq!(errors.0.lock().unwrap().len(), extra);
        }
    }

    #[derive(Clone)]
    struct LoggedUser(uuid::Uuid);

    impl crate::auth::AuthenticatedUser for LoggedUser {
        fn id(&self) -> uuid::Uuid {
            self.0
        }

        fn email(&self) -> &str {
            "logged@example.test"
        }
    }

    struct AlwaysAuthenticated;

    impl crate::auth::AuthenticationProvider for AlwaysAuthenticated {
        async fn authenticate(
            &self,
            _: &axum::http::request::Parts,
        ) -> Result<Option<crate::auth::AuthIdentity>, ApiError> {
            Ok(Some(crate::auth::AuthIdentity {
                issuer: "issuer".into(),
                subject: "subject".into(),
                profile: None,
            }))
        }
    }

    struct FixedResolver(uuid::Uuid);

    impl crate::auth::UserResolver for FixedResolver {
        type User = LoggedUser;

        async fn resolve(
            &self,
            _: &crate::auth::AuthIdentity,
        ) -> anyhow::Result<Option<Self::User>> {
            Ok(Some(LoggedUser(self.0)))
        }
    }

    #[tokio::test]
    async fn json_logs_correlate_request_and_user_without_leaking_query_or_headers() {
        let user_id = uuid::Uuid::from_u128(0x0190_0000_0000_7000_8000_0000_0000_0042);
        let logs = CapturedLogs::default();
        // Con un único dispatcher registrado, tracing calcula el interés de cada callsite nuevo
        // con el subscriber del hilo que lo registra: un test paralelo sin subscriber dejaría
        // desactivados globalmente los eventos de tower-http. Un segundo dispatcher vivo obliga
        // a calcularlo con todos los registrados, incluido el de este test.
        let _second_dispatcher =
            tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
        let _guard = tracing::subscriber::set_default(build_subscriber(
            LogFormat::Json,
            EnvFilter::new("info"),
            logs.clone(),
            false,
            Vec::new(),
        ));
        // Recalcula los callsites que otros tests registraron antes sin subscriber.
        tracing::callsite::rebuild_interest_cache();
        let router = crate::Application::new(
            Router::new()
                .route(
                    "/items/{id}",
                    get(
                        |crate::auth::CurrentUser(_): crate::auth::CurrentUser<LoggedUser>| async {
                            "ok"
                        },
                    ),
                )
                .with_state(crate::auth::AuthService::new(
                    AlwaysAuthenticated,
                    FixedResolver(user_id),
                )),
            utoipa::openapi::OpenApi::new(
                utoipa::openapi::Info::new("logs", "1"),
                utoipa::openapi::Paths::new(),
            ),
        )
        .into_router();

        let response = router
            .clone()
            .oneshot(
                axum::http::Request::get("/items/7?after=CURSOR-SECRETO&name=Persona")
                    .header("authorization", "Bearer TOKEN-SECRETO")
                    .header(&REQUEST_ID_HEADER, "trace-42")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let health = router
            .oneshot(
                axum::http::Request::get("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);

        let output = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        let events: Vec<serde_json::Value> = output
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let response_event = events
            .iter()
            .find(|event| event["message"] == "finished processing request")
            .unwrap_or_else(|| panic!("sin evento de respuesta: {output}"));
        assert_eq!(response_event["status"], 200);
        assert!(response_event["latency"].is_string());
        let span = &response_event["span"];
        assert_eq!(span["method"], "GET");
        assert_eq!(span["route"], "/items/{id}");
        assert_eq!(span["path"], "/items/7");
        assert_eq!(span["request_id"], "trace-42");
        assert_eq!(span["user_id"], user_id.to_string());

        for secret in [
            "CURSOR-SECRETO",
            "Persona",
            "TOKEN-SECRETO",
            "authorization",
        ] {
            assert!(
                !output.contains(secret),
                "{secret} aparece en los logs: {output}"
            );
        }
        assert!(
            !output.contains("/health"),
            "las sondas no deben trazarse: {output}"
        );
    }
}
