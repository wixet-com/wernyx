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
        );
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
}

#[cfg(not(feature = "runtime-lambda"))]
#[test]
fn invalid_port_fails_before_authentication_and_database_access() {
    for value in ["", "0", "65536", "-1", "not-a-port"] {
        let mut command = command();
        command.env("PORT", value);
        assert!(rejected(command).contains("PORT debe ser un entero entre 1 y 65535"));
    }
}

#[cfg(feature = "runtime-lambda")]
#[test]
fn lambda_ignores_http_listener_port() {
    let mut command = command();
    command.env("PORT", "not-a-port");
    let message = rejected(command);
    assert!(message.contains("AUTH_PROVIDER"));
    assert!(!message.contains("PORT debe ser"));
}

#[test]
fn selected_provider_must_be_compiled_and_configured() {
    let aws = startup(Some("aws-gateway"));
    if cfg!(feature = "auth-aws-gateway") {
        assert!(aws.contains("AUTH_AWS_API_ID"));
    } else {
        assert!(aws.contains("--features auth-aws-gateway"));
    }
    let jwt = startup(Some("better-auth-jwt"));
    if cfg!(feature = "auth-better-auth-jwt") {
        assert!(jwt.contains("AUTH_ISSUER"));
    } else {
        assert!(jwt.contains("--features auth-better-auth-jwt"));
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

#[cfg(feature = "auth-aws-gateway")]
#[test]
fn aws_configuration_is_checked_without_entering_lambda_runtime() {
    let mut command = command();
    command
        .env("AUTH_PROVIDER", "aws-gateway")
        .env("AUTH_AWS_API_ID", "valid123")
        .env("AUTH_AWS_ACCOUNT_ID", "not-an-account")
        .env("AUTH_ISSUER", "https://auth.example.test");
    assert!(rejected(command).contains("AUTH_AWS_ACCOUNT_ID"));
}
