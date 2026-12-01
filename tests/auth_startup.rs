//! Los casos de configuración inválida fallan antes de conectar a PostgreSQL.
use std::process::Command;

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_prueba_axum"));
    command
        .env_clear()
        .env(
            "DATABASE_URL",
            "postgres://test:secret-not-for-logs@127.0.0.1:1/test",
        )
        // Clave fija exclusivamente para este proceso de prueba.
        .env(
            "CURSOR_HMAC_KEY",
            "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=",
        )
        .env("MCP_RESOURCE_URL", "https://api.example.test/mcp")
        // Estas pruebas cubren autenticación; las métricas tienen las suyas.
        .env("OTEL_SDK_DISABLED", "true");
    command
}

fn rejected(mut command: Command) -> String {
    let output = command.output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!stderr.contains("secret-not-for-logs"));
    assert!(!stderr.to_lowercase().contains("connection refused"));
    stderr
}

fn startup(provider: Option<&str>) -> String {
    let mut command = command();
    if let Some(provider) = provider {
        command.env("AUTH_PROVIDER", provider);
    }
    rejected(command)
}

#[test]
fn missing_and_unknown_providers_fail_closed() {
    assert!(startup(None).contains("AUTH_PROVIDER"));
    assert!(startup(Some("anonymous-fallback")).contains("AUTH_PROVIDER"));
    // Eliminado en 0.2.0: la API siempre verifica el token (ver CHANGELOG).
    assert!(
        startup(Some("aws-gateway"))
            .contains("AUTH_PROVIDER debe ser better-auth-jwt, cognito o jwt")
    );
}

/// Sin `AWS_LAMBDA_RUNTIME_API` ni `WX_RUNTIME`, el runtime es HTTP en cualquier build.
#[test]
fn invalid_port_fails_before_authentication_and_database_access() {
    for value in ["", "0", "65536", "-1", "not-a-port"] {
        let mut command = command();
        command.env("PORT", value);
        assert!(rejected(command).contains("PORT debe ser un entero entre 1 y 65535"));
    }
}

#[test]
fn lambda_is_detected_by_its_runtime_api_and_ignores_the_listener_port() {
    let mut command = command();
    command
        .env("AWS_LAMBDA_RUNTIME_API", "127.0.0.1:9001")
        .env("PORT", "not-a-port");
    let message = rejected(command);
    assert!(!message.contains("PORT debe ser"));
    if cfg!(feature = "runtime-lambda") {
        assert!(message.contains("AUTH_PROVIDER"));
    } else {
        // Sin el runtime compilado no se sirve HTTP en su lugar.
        assert!(message.contains("--features runtime-lambda"));
        assert!(message.contains("WX_RUNTIME=http"));
    }
}

#[test]
fn explicit_runtime_overrides_detection() {
    // Lambda Web Adapter: servidor HTTP dentro de Lambda.
    let mut http_in_lambda = command();
    http_in_lambda
        .env("AWS_LAMBDA_RUNTIME_API", "127.0.0.1:9001")
        .env("WX_RUNTIME", "http")
        .env("PORT", "not-a-port");
    assert!(rejected(http_in_lambda).contains("PORT debe ser"));

    let mut forced_lambda = command();
    forced_lambda
        .env("WX_RUNTIME", "lambda")
        .env("PORT", "not-a-port");
    let message = rejected(forced_lambda);
    if cfg!(feature = "runtime-lambda") {
        assert!(message.contains("AUTH_PROVIDER"));
    } else {
        assert!(message.contains("--features runtime-lambda"));
    }

    let mut unknown = command();
    unknown.env("WX_RUNTIME", "container");
    let message = rejected(unknown);
    assert!(message.contains("WX_RUNTIME debe ser http o lambda"));
    assert!(!message.contains("container"));
}

#[test]
fn selected_provider_must_be_compiled_and_configured() {
    // Cada provider exige su feature y, compilado, su primera variable obligatoria.
    for (provider, feature, compiled, first_variable) in [
        (
            "better-auth-jwt",
            "auth-better-auth-jwt",
            cfg!(feature = "auth-better-auth-jwt"),
            "AUTH_ISSUER",
        ),
        (
            "jwt",
            "auth-jwt",
            cfg!(feature = "auth-jwt"),
            "AUTH_JWT_ALGORITHM",
        ),
        (
            "cognito",
            "auth-cognito",
            cfg!(feature = "auth-cognito"),
            "AUTH_COGNITO_TOKEN_USE",
        ),
    ] {
        let message = startup(Some(provider));
        if compiled {
            assert!(message.contains(first_variable), "{provider}: {message}");
        } else {
            assert!(
                message.contains(&format!("--features {feature}")),
                "{provider}: {message}"
            );
        }
    }
}

#[cfg(feature = "auth-jwt")]
#[test]
fn generic_jwt_requires_an_explicit_supported_algorithm() {
    for (algorithm, expected) in [
        ("HS256", "AUTH_JWT_ALGORITHM debe ser EdDSA, RS256 o ES256"),
        ("rs256", "AUTH_JWT_ALGORITHM debe ser EdDSA, RS256 o ES256"),
        // Válido: la configuración sigue hasta la primera variable que falta.
        ("RS256", "AUTH_ISSUER"),
    ] {
        let mut command = command();
        command
            .env("AUTH_PROVIDER", "jwt")
            .env("AUTH_JWT_ALGORITHM", algorithm);
        let message = rejected(command);
        assert!(message.contains(expected), "{algorithm}: {message}");
        if algorithm != "RS256" {
            assert!(!message.contains(algorithm), "no repetir el valor recibido");
        }
    }
}

#[cfg(feature = "auth-cognito")]
#[test]
fn cognito_configuration_is_checked_before_jwks_or_database_access() {
    for (name, value, expected) in [
        (
            "AUTH_COGNITO_TOKEN_USE",
            "refresh",
            "AUTH_COGNITO_TOKEN_USE debe ser access o id",
        ),
        (
            "AUTH_COGNITO_USER_POOL_ID",
            "evil.example/x_abc",
            "AUTH_COGNITO_USER_POOL_ID",
        ),
        (
            "AUTH_COGNITO_CLIENT_ID",
            "client/1",
            "AUTH_COGNITO_CLIENT_ID",
        ),
        ("AUTH_JWKS_CACHE_SECONDS", "0", "AUTH_JWKS_CACHE_SECONDS"),
    ] {
        let mut command = command();
        command
            .env("AUTH_PROVIDER", "cognito")
            .env("AUTH_COGNITO_TOKEN_USE", "access")
            .env("AUTH_COGNITO_USER_POOL_ID", "eu-west-1_AbCdEf123")
            .env("AUTH_COGNITO_CLIENT_ID", "client1")
            .env(name, value);
        let message = rejected(command);
        assert!(message.contains(expected), "{name}: {message}");
        assert!(!message.contains("error sending request"));
    }
}

#[cfg(feature = "auth-better-auth-jwt")]
#[test]
fn jwt_configuration_is_checked_before_jwks_or_database_access() {
    for (name, value) in [
        ("AUTH_JWKS_URL", "http://not-loopback.invalid/keys"),
        ("AUTH_JWKS_CACHE_SECONDS", "0"),
        ("AUTH_HTTP_TIMEOUT_SECONDS", "0"),
    ] {
        let mut command = command();
        command
            .env("AUTH_PROVIDER", "better-auth-jwt")
            .env("AUTH_ISSUER", "https://auth.example.test")
            .env("AUTH_AUDIENCE", "application")
            .env("AUTH_JWKS_URL", "http://127.0.0.1:1/keys")
            .env(name, value);
        let message = rejected(command);
        assert!(!message.contains("error sending request"));
    }
}

/// Configuración válida hasta el arranque de métricas, que ocurre antes de conectar.
#[cfg(all(feature = "otel", feature = "auth-better-auth-jwt"))]
fn otel_startup() -> Command {
    let mut command = command();
    command
        .env_remove("OTEL_SDK_DISABLED")
        .env("AUTH_PROVIDER", "better-auth-jwt")
        .env("AUTH_ISSUER", "https://auth.example.test")
        .env("AUTH_AUDIENCE", "application")
        .env("AUTH_JWKS_URL", "http://127.0.0.1:1/keys");
    command
}

#[cfg(all(feature = "otel", feature = "auth-better-auth-jwt"))]
#[test]
fn otel_requires_explicit_valid_configuration() {
    assert!(rejected(otel_startup()).contains("OTEL_SERVICE_NAME"));
    let mut command = otel_startup();
    command.env("OTEL_SDK_DISABLED", "maybe");
    assert!(rejected(command).contains("OTEL_SDK_DISABLED"));
    let mut command = otel_startup();
    command
        .env("OTEL_SERVICE_NAME", "api")
        .env("OTEL_METRICS_EXPORTER", "console");
    assert!(rejected(command).contains("OTEL_METRICS_EXPORTER"));
    let mut command = otel_startup();
    command
        .env("OTEL_SERVICE_NAME", "señal")
        .env("OTEL_METRICS_EXPORTER", "emf");
    assert!(rejected(command).contains("namespace"));
}

/// La URL del recurso MCP es la audiencia exacta de sus tokens: sin ella, o sin su forma
/// canónica, la aplicación no arranca.
#[cfg(feature = "auth-better-auth-jwt")]
#[test]
fn mcp_resource_url_is_required_canonical_and_distinct_from_the_api_audience() {
    let configured = |resource: Option<&str>, audience: &str| {
        let mut command = command();
        command
            .env_remove("MCP_RESOURCE_URL")
            .env("AUTH_PROVIDER", "better-auth-jwt")
            .env("AUTH_ISSUER", "https://auth.example.test")
            .env("AUTH_AUDIENCE", audience)
            .env("AUTH_JWKS_URL", "http://127.0.0.1:1/keys");
        if let Some(resource) = resource {
            command.env("MCP_RESOURCE_URL", resource);
        }
        rejected(command)
    };
    for resource in [
        None,
        Some("http://api.example.test/mcp"),
        Some("https://api.example.test/mcp/"),
        Some("https://api.example.test/other"),
        Some("https://API.example.test/mcp"),
        Some("https://api.example.test/mcp?x=1"),
    ] {
        let message = configured(resource, "application");
        assert!(
            message.contains("MCP_RESOURCE_URL"),
            "{resource:?}: {message}"
        );
        assert!(!message.contains("error sending request"));
    }
    let message = configured(
        Some("https://api.example.test/mcp"),
        "https://api.example.test/mcp",
    );
    assert!(message.contains("AUTH_AUDIENCE"), "{message}");
}
