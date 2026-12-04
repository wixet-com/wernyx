//! Tool definition and execution: arguments → validated input → application function →
//! result or error with the API codes.

use std::{collections::HashMap, future::Future, pin::Pin, sync::Arc, time::Instant};

use rmcp::{
    handler::server::tool::{schema_for_input, schema_for_output},
    model::{CallToolResult, JsonObject, ToolAnnotations},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use tracing::Instrument as _;
use validator::{Validate, ValidationErrors};

use super::metrics::{McpMetrics, Outcome};
use crate::{
    application::ApplicationError,
    auth::AuthenticatedUser,
    http::{ApiError, ApiErrorResponse},
};

/// OAuth scope required for any access to `/mcp`; enough for read-only tools.
pub const READ_SCOPE: &str = "mcp:read";

/// Input of a tool without arguments. Rejects any property, like all input.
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

/// A complete operation the model can invoke.
///
/// The function receives the state (like `State` in a handler), the token's local user and the
/// already deserialized and validated input, and calls a use case. It never receives the owner
/// in the input: it always comes from the user.
///
/// Rules checked at startup ([`Resources::mcp`](crate::Resources::mcp) fails):
///
/// - Name in ASCII `snake_case`, 1 to 64 characters, unique on the server.
/// - Non-empty description: it is what the model reads to decide when to use it.
/// - The input is an object with `#[serde(deny_unknown_fields)]`, or [`NoInput`].
/// - The output is an object (struct with fields), not a list or a bare value.
pub struct Tool<U> {
    definition: rmcp::model::Tool,
    call: Call<U>,
    problem: Option<String>,
}

impl<U: AuthenticatedUser> Tool<U> {
    /// Tool that only reads the user's data: annotated as read-only, idempotent and without
    /// effects outside the service. Authorized by [`READ_SCOPE`].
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
            problems.push("the name must be ASCII snake_case of 1 to 64 characters");
        }
        if description.trim().is_empty() {
            problems.push("missing description");
        }
        let input_schema = match schema_for_input::<I>() {
            Ok(schema) => {
                if schema.get("additionalProperties") != Some(&Value::Bool(false)) {
                    problems.push("the input must declare #[serde(deny_unknown_fields)]");
                }
                schema
            }
            Err(_) => {
                problems.push("the input must be an object");
                Default::default()
            }
        };
        let output_schema = schema_for_output::<O>();
        if output_schema.get("type") != Some(&Value::String("object".into())) {
            problems.push("the output must be an object");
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
                // The serde message may include received values: it is not exposed.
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

    /// Human-readable title for the client interface.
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

/// Tools of a server. Each application module provides its own and bootstrap joins them with
/// [`Tools::merge`].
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
            anyhow::bail!("The MCP server has no tools");
        }
        let mut by_name = HashMap::new();
        let mut definitions = Vec::new();
        for tool in self.tools {
            let name = tool.definition.name.to_string();
            if let Some(problem) = tool.problem {
                anyhow::bail!("Invalid MCP tool `{name}`: {problem}");
            }
            if by_name.contains_key(&name) {
                anyhow::bail!("Duplicate MCP tool `{name}`");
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

/// Registered tools, shared by all requests.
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

    /// `None` if no tool with that name exists.
    pub async fn call(
        &self,
        name: &str,
        user: Arc<U>,
        arguments: JsonObject,
    ) -> Option<CallToolResult> {
        let (name, entry) = self.by_name.get_key_value(name)?;
        let started = Instant::now();
        // Child of the `POST /mcp` request span: in a trace, each call shows as its own tool.
        // Its fields follow the OpenTelemetry semantic conventions for MCP.
        let span = tracing::info_span!(
            "mcp_tool",
            "otel.name" = %format_args!("tools/call {name}"),
            "gen_ai.tool.name" = %name,
            "error.type" = tracing::field::Empty,
        );
        let execution = (entry.call)(user, arguments).instrument(span.clone()).await;
        let (result, outcome) = execution.into_result();
        if let Some(error) = outcome.error_type() {
            span.record("error.type", error);
        }
        // The name comes from the registry, never from the received text: bounded cardinality.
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
    /// A tool's failures are results with `isError` (the model can read them and correct the
    /// arguments), with the same body as the equivalent HTTP response.
    fn into_result(self) -> (CallToolResult, Outcome) {
        match self {
            Self::Completed(value) => (CallToolResult::structured(value), Outcome::Ok),
            Self::InvalidArguments => (
                error_result(&ApiErrorResponse {
                    code: "invalid_arguments".into(),
                    message: "Missing required arguments, unknown fields or invalid types".into(),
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
            Ok(_) => panic!("the tool should have been rejected"),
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
        assert!(problem(Tool::read_only("ok", " ", (), output::<NoInput>)).contains("description"));
        assert!(
            problem(Tool::read_only("ok", "Desc", (), output::<Lenient>))
                .contains("deny_unknown_fields")
        );
        assert!(problem(Tool::read_only("ok", "Desc", (), list::<NoInput>)).contains("output"));

        let duplicated = registry(
            Tools::new()
                .tool(Tool::read_only("same", "Desc", (), output::<NoInput>))
                .merge(Tools::new().tool(Tool::read_only("same", "Desc", (), output::<NoInput>))),
        );
        assert!(duplicated.err().unwrap().to_string().contains("Duplicate"));
        assert!(registry(Tools::new()).is_err());
    }

    #[test]
    fn read_only_tools_are_annotated_as_such() {
        let tool = Tool::<User>::read_only("ok", "Desc", (), output::<NoInput>).title("Title");
        let annotations = tool.definition.annotations.unwrap();
        assert_eq!(annotations.read_only_hint, Some(true));
        assert_eq!(annotations.destructive_hint, Some(false));
        assert_eq!(annotations.idempotent_hint, Some(true));
        assert_eq!(annotations.open_world_hint, Some(false));
        assert_eq!(tool.definition.title.as_deref(), Some("Title"));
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

        // An unknown tool is never executed nor creates series with the received name.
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
