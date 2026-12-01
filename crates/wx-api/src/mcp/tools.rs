//! Definición de tools y su ejecución: argumentos → entrada validada → función de la
//! aplicación → resultado o error con los códigos de la API.

use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc, time::Instant};

use rmcp::{
    handler::server::tool::{schema_for_input, schema_for_output},
    model::{CallToolResult, JsonObject, ToolAnnotations},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use validator::{Validate, ValidationErrors};

use super::metrics::{McpMetrics, Outcome};
use crate::{
    application::ApplicationError,
    auth::AuthenticatedUser,
    http::{ApiError, ApiErrorResponse},
};

/// Scope OAuth que exige todo acceso a `/mcp`; basta para las tools de solo lectura.
pub const READ_SCOPE: &str = "mcp:read";

/// Entrada de una tool sin argumentos. Rechaza cualquier propiedad, como toda entrada.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct NoInput {}

impl Validate for NoInput {
    fn validate(&self) -> Result<(), ValidationErrors> {
        Ok(())
    }
}

type ToolFuture = Pin<Box<dyn Future<Output = Execution> + Send>>;
type Call<U> = Arc<dyn Fn(Arc<U>, JsonObject) -> ToolFuture + Send + Sync>;

/// Una operación completa que el modelo puede invocar.
///
/// La función recibe el estado (como `State` en un handler), el usuario local del token y la
/// entrada ya deserializada y validada, y llama a un caso de uso. Nunca recibe el
/// propietario en la entrada: sale siempre del usuario.
///
/// Reglas que se comprueban al arrancar ([`Resources::mcp`](crate::Resources::mcp) falla):
///
/// - Nombre en `snake_case` ASCII, de 1 a 64 caracteres, único en el servidor.
/// - Descripción no vacía: es lo que lee el modelo para decidir cuándo usarla.
/// - La entrada es un objeto con `#[serde(deny_unknown_fields)]`, o [`NoInput`].
/// - La salida es un objeto (struct con campos), no una lista ni un valor suelto.
pub struct Tool<U> {
    definition: rmcp::model::Tool,
    call: Call<U>,
    problem: Option<String>,
}

impl<U: AuthenticatedUser> Tool<U> {
    /// Tool que solo lee datos del usuario: anotada como de solo lectura, idempotente y sin
    /// efectos fuera del servicio. La autoriza [`READ_SCOPE`].
    pub fn read_only<S, I, O, F, Fut>(
        name: &'static str,
        description: &'static str,
        state: S,
        handler: F,
    ) -> Self
    where
        S: Clone + Send + Sync + 'static,
        I: DeserializeOwned + JsonSchema + Validate + Send + 'static,
        O: Serialize + JsonSchema + 'static,
        F: Fn(S, Arc<U>, I) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<O, ApplicationError>> + Send + 'static,
    {
        let mut problems = Vec::new();
        if !is_valid_name(name) {
            problems.push("el nombre debe ser snake_case ASCII de 1 a 64 caracteres");
        }
        if description.trim().is_empty() {
            problems.push("falta la descripción");
        }
        let input_schema = match schema_for_input::<I>() {
            Ok(schema) => {
                if schema.get("additionalProperties") != Some(&Value::Bool(false)) {
                    problems.push("la entrada debe declarar #[serde(deny_unknown_fields)]");
                }
                schema
            }
            Err(_) => {
                problems.push("la entrada debe ser un objeto");
                Default::default()
            }
        };
        let output_schema = schema_for_output::<O>();
        if output_schema.get("type") != Some(&Value::String("object".into())) {
            problems.push("la salida debe ser un objeto");
        }
        let definition = rmcp::model::Tool::new(name, description, input_schema)
            .with_raw_output_schema(output_schema)
            .with_annotations(
                ToolAnnotations::new()
                    .read_only(true)
                    .destructive(false)
                    .idempotent(true)
                    .open_world(false),
            );
        let handler = Arc::new(handler);
        let call: Call<U> = Arc::new(move |user, arguments| {
            let state = state.clone();
            let handler = Arc::clone(&handler);
            Box::pin(async move {
                // El mensaje de serde puede incluir valores recibidos: no se expone.
                let Ok(input) = serde_json::from_value::<I>(Value::Object(arguments)) else {
                    return Execution::InvalidArguments;
                };
                if let Err(errors) = input.validate() {
                    return Execution::Invalid(errors);
                }
                match handler(state, user, input).await {
                    Ok(output) => match serde_json::to_value(output) {
                        Ok(value) => Execution::Completed(value),
                        Err(error) => Execution::Failed(ApplicationError::Internal(error.into())),
                    },
                    Err(error) => Execution::Failed(error),
                }
            })
        });
        Self {
            definition,
            call,
            problem: (!problems.is_empty()).then(|| problems.join("; ")),
        }
    }

    /// Título legible para la interfaz del cliente.
    pub fn title(mut self, title: &'static str) -> Self {
        self.definition = self.definition.with_title(title);
        self
    }
}

fn is_valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Tools de un servidor. Cada módulo de la aplicación aporta las suyas y bootstrap las une
/// con [`Tools::merge`].
pub struct Tools<U> {
    tools: Vec<Tool<U>>,
}

impl<U: AuthenticatedUser> Default for Tools<U> {
    fn default() -> Self {
        Self::new()
    }
}

impl<U: AuthenticatedUser> Tools<U> {
    pub fn new() -> Self {
        Self { tools: Vec::new() }
    }

    pub fn tool(mut self, tool: Tool<U>) -> Self {
        self.tools.push(tool);
        self
    }

    pub fn merge(mut self, other: Tools<U>) -> Self {
        self.tools.extend(other.tools);
        self
    }

    pub(crate) fn into_registry(self, metrics: McpMetrics) -> anyhow::Result<Registry<U>> {
        if self.tools.is_empty() {
            anyhow::bail!("El servidor MCP no tiene tools");
        }
        let mut by_name = HashMap::new();
        let mut definitions = Vec::new();
        for tool in self.tools {
            let name = tool.definition.name.to_string();
            if let Some(problem) = tool.problem {
                anyhow::bail!("Tool MCP `{name}` no válida: {problem}");
            }
            if by_name.contains_key(&name) {
                anyhow::bail!("Tool MCP `{name}` duplicada");
            }
            definitions.push(tool.definition.clone());
            by_name.insert(
                name,
                Entry {
                    definition: tool.definition,
                    call: tool.call,
                },
            );
        }
        Ok(Registry {
            definitions: definitions.into(),
            by_name: Arc::new(by_name),
            metrics,
        })
    }
}

struct Entry<U> {
    definition: rmcp::model::Tool,
    call: Call<U>,
}

/// Tools registradas, compartidas por todas las peticiones.
pub(crate) struct Registry<U> {
    definitions: Arc<[rmcp::model::Tool]>,
    by_name: Arc<HashMap<String, Entry<U>>>,
    metrics: McpMetrics,
}

impl<U> Clone for Registry<U> {
    fn clone(&self) -> Self {
        Self {
            definitions: Arc::clone(&self.definitions),
            by_name: Arc::clone(&self.by_name),
            metrics: self.metrics.clone(),
        }
    }
}

impl<U: AuthenticatedUser> Registry<U> {
    pub fn definitions(&self) -> Vec<rmcp::model::Tool> {
        self.definitions.to_vec()
    }

    pub fn definition(&self, name: &str) -> Option<rmcp::model::Tool> {
        self.by_name.get(name).map(|entry| entry.definition.clone())
    }

    /// `None` si no existe una tool con ese nombre.
    pub async fn call(
        &self,
        name: &str,
        user: Arc<U>,
        arguments: JsonObject,
    ) -> Option<CallToolResult> {
        let (name, entry) = self.by_name.get_key_value(name)?;
        let started = Instant::now();
        let execution = (entry.call)(user, arguments).await;
        let (result, outcome) = execution.into_result();
        // El nombre viene del registro, nunca del texto recibido: cardinalidad acotada.
        self.metrics.tool_called(name, outcome, started);
        Some(result)
    }
}

enum Execution {
    Completed(Value),
    InvalidArguments,
    Invalid(ValidationErrors),
    Failed(ApplicationError),
}

impl Execution {
    /// Los fallos de una tool son resultados con `isError` (el modelo puede leerlos y
    /// corregir los argumentos), con el mismo cuerpo que la respuesta HTTP equivalente.
    fn into_result(self) -> (CallToolResult, Outcome) {
        match self {
            Self::Completed(value) => (CallToolResult::structured(value), Outcome::Ok),
            Self::InvalidArguments => (
                error_result(&ApiErrorResponse {
                    code: "invalid_arguments".into(),
                    message: "Faltan argumentos obligatorios, sobran campos o sus tipos no son \
                              válidos"
                        .into(),
                    errors: None,
                }),
                Outcome::InvalidArguments,
            ),
            Self::Invalid(errors) => {
                let (_, body) = ApiError::Validation(errors).into_parts();
                (error_result(&body), Outcome::ValidationError)
            }
            Self::Failed(error) => {
                let (status, body) = ApiError::from(error).into_parts();
                (error_result(&body), Outcome::from_status(status))
            }
        }
    }
}

fn error_result(body: &ApiErrorResponse) -> CallToolResult {
    CallToolResult::structured_error(serde_json::to_value(body).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct User;
    impl AuthenticatedUser for User {
        fn id(&self) -> uuid::Uuid {
            uuid::Uuid::nil()
        }
        fn email(&self) -> &str {
            ""
        }
    }

    #[derive(Deserialize, JsonSchema, Validate)]
    #[serde(deny_unknown_fields)]
    struct Strict {
        #[allow(dead_code)]
        name: String,
    }

    #[derive(Deserialize, JsonSchema, Validate)]
    struct Lenient {
        #[allow(dead_code)]
        name: String,
    }

    #[derive(Serialize, JsonSchema)]
    struct Output {
        ok: bool,
    }

    async fn output<I>(_: (), _: Arc<User>, _: I) -> Result<Output, ApplicationError> {
        Ok(Output { ok: true })
    }

    async fn list<I>(_: (), _: Arc<User>, _: I) -> Result<Vec<Output>, ApplicationError> {
        Ok(Vec::new())
    }

    fn registry(tools: Tools<User>) -> anyhow::Result<Registry<User>> {
        let meter = opentelemetry::global::meter("test");
        tools.into_registry(McpMetrics::new(&meter))
    }

    fn problem(tool: Tool<User>) -> String {
        match registry(Tools::new().tool(tool)) {
            Ok(_) => panic!("la tool debía rechazarse"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn tool_rules_are_checked_at_startup() {
        assert!(
            registry(Tools::new().tool(Tool::read_only("ok", "Desc", (), output::<Strict>)))
                .is_ok()
        );
        assert!(
            registry(Tools::new().tool(Tool::read_only("ok", "Desc", (), output::<NoInput>)))
                .is_ok()
        );

        assert!(
            problem(Tool::read_only("Bad-Name", "Desc", (), output::<NoInput>))
                .contains("snake_case")
        );
        assert!(problem(Tool::read_only("", "Desc", (), output::<NoInput>)).contains("snake_case"));
        assert!(problem(Tool::read_only("ok", " ", (), output::<NoInput>)).contains("descripción"));
        assert!(
            problem(Tool::read_only("ok", "Desc", (), output::<Lenient>))
                .contains("deny_unknown_fields")
        );
        assert!(problem(Tool::read_only("ok", "Desc", (), list::<NoInput>)).contains("salida"));

        let duplicated = registry(
            Tools::new()
                .tool(Tool::read_only("same", "Desc", (), output::<NoInput>))
                .merge(Tools::new().tool(Tool::read_only("same", "Desc", (), output::<NoInput>))),
        );
        assert!(duplicated.err().unwrap().to_string().contains("duplicada"));
        assert!(registry(Tools::new()).is_err());
    }

    #[test]
    fn read_only_tools_are_annotated_as_such() {
        let tool = Tool::<User>::read_only("ok", "Desc", (), output::<NoInput>).title("Título");
        let annotations = tool.definition.annotations.unwrap();
        assert_eq!(annotations.read_only_hint, Some(true));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(annotations.idempotent_hint, Some(true));
        assert_eq!(annotations.open_world_hint, Some(false));
        assert_eq!(tool.definition.title.as_deref(), Some("Título"));
        assert_eq!(
            tool.definition.output_schema.unwrap()["type"],
            Value::String("object".into())
        );
    }

    async fn missing(_: (), _: Arc<User>, _: NoInput) -> Result<Output, ApplicationError> {
        Err(ApplicationError::NotFound)
    }

    #[tokio::test]
    async fn tool_calls_are_measured_by_registered_name_and_outcome() {
        use crate::metrics::testing::{TestMetrics, attribute};

        let metrics = TestMetrics::new();
        let registry = Tools::new()
            .tool(Tool::read_only("ok", "Desc", (), output::<NoInput>))
            .tool(Tool::read_only("missing", "Desc", (), missing))
            .into_registry(McpMetrics::new(&metrics.meter()))
            .unwrap();
        let user = Arc::new(User);
        let call = |name: &'static str, arguments: Value| {
            let registry = registry.clone();
            let user = Arc::clone(&user);
            async move {
                registry
                    .call(name, user, arguments.as_object().unwrap().clone())
                    .await
            }
        };

        // Una tool desconocida no llega a ejecutarse ni crea series con el nombre recibido.
        assert!(call("unknown_tool", serde_json::json!({})).await.is_none());
        assert!(metrics.points("mcp.server.operation.duration").is_empty());

        assert!(call("ok", serde_json::json!({})).await.unwrap().is_error == Some(false));
        assert!(
            call("ok", serde_json::json!({"x": 1}))
                .await
                .unwrap()
                .is_error
                == Some(true)
        );
        assert!(
            call("missing", serde_json::json!({}))
                .await
                .unwrap()
                .is_error
                == Some(true)
        );

        let mut points: Vec<_> = metrics
            .points("mcp.server.operation.duration")
            .into_iter()
            .map(|(attributes, count)| {
                (
                    attribute(&attributes, "gen_ai.tool.name").unwrap(),
                    attribute(&attributes, "error.type"),
                    attribute(&attributes, "mcp.method.name").unwrap(),
                    count,
                )
            })
            .collect();
        points.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert_eq!(
            points,
            [
                (
                    "missing".into(),
                    Some("not_found".into()),
                    "tools/call".into(),
                    1.0
                ),
                ("ok".into(), None, "tools/call".into(), 1.0),
                (
                    "ok".into(),
                    Some("invalid_arguments".into()),
                    "tools/call".into(),
                    1.0
                ),
            ]
        );
    }
}
