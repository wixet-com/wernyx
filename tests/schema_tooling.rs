//! Comprobaciones del flujo de esquema (ver `docs/ai/database-schema.md`).
//!
//! - `tooling_schema_converges`: en una base nueva, `pg-schema-diff apply` deja el esquema en el
//!   estado de `schema.sql` y el siguiente `plan` sale vacío. Detecta objetos que pg-schema-diff
//!   no sabe representar (se recrearían en cada despliegue) y hazards nuevos en un alta limpia.
//! - `tooling_cornucopia_is_up_to_date`: regenerar Cornucopia desde `schema.sql` y `sql/queries/`
//!   produce exactamente `crates/database`. Detecta SQL cambiado sin regenerar y ediciones
//!   manuales del código generado.
//!
//! Ignoradas por defecto: necesitan un servidor PostgreSQL 18 **desechable** y las herramientas.
//!
//! ```sh
//! TEST_DATABASE_URL=postgres://usuario:clave@localhost:5432/postgres \
//!   cargo test --test schema_tooling -- --ignored
//! ```
//!
//! `PG_SCHEMA_DIFF` y `CORNUCOPIA` permiten indicar la ruta de los binarios (por defecto se buscan
//! en el `PATH`). Solo se escribe en una base temporal creada y borrada por la propia prueba. Los
//! mensajes nunca incluyen la URL, que lleva credenciales.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tokio_postgres::NoTls;

#[tokio::test]
#[ignore = "requiere TEST_DATABASE_URL (PostgreSQL 18 desechable) y pg-schema-diff"]
async fn tooling_schema_converges() {
    let url = test_database_url();
    let (admin, connection) = tokio_postgres::connect(&url, NoTls)
        .await
        .expect("no se pudo conectar a TEST_DATABASE_URL");
    tokio::spawn(connection);

    let database = format!("wx_schema_check_{}", unique_suffix());
    admin
        .batch_execute(&format!("CREATE DATABASE {database}"))
        .await
        .expect("no se pudo crear la base temporal");

    let dsn = with_database(&url, &database);
    let result = check_convergence(&dsn);

    admin
        .batch_execute(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .await
        .expect("no se pudo borrar la base temporal");
    if let Err(message) = result {
        panic!("{message}");
    }
}

fn check_convergence(dsn: &str) -> Result<(), String> {
    let pg_schema_diff = tool("PG_SCHEMA_DIFF", "pg-schema-diff");
    let schema_dir = root().join("sql/schema");
    let schema_dir = schema_dir.to_str().unwrap();

    let apply = run(Command::new(&pg_schema_diff).args([
        "apply",
        "--from-dsn",
        dsn,
        "--to-dir",
        schema_dir,
        // Sin --allow-hazards: un alta limpia del esquema actual no tiene ninguno.
        "--skip-confirm-prompt",
    ]))?;
    if !apply.status.success() {
        return Err(format!(
            "pg-schema-diff apply falló sobre una base vacía. Si es por un hazard, el esquema ha \
             añadido un objeto que pg-schema-diff no puede ordenar con seguridad ni siquiera en un \
             alta limpia (p. ej. funciones no SQL o secuencias sin propietario): revisarlo y acordar \
             la excepción antes de autorizarlo aquí (docs/ai/database-schema.md).\n{}",
            stderr(&apply)
        ));
    }

    let plan = run(Command::new(&pg_schema_diff).args([
        "plan",
        "--from-dsn",
        dsn,
        "--to-dir",
        schema_dir,
        "--output-format",
        "json",
    ]))?;
    if !plan.status.success() {
        return Err(format!("pg-schema-diff plan falló:\n{}", stderr(&plan)));
    }
    let plan: serde_json::Value = serde_json::from_slice(&plan.stdout)
        .map_err(|error| format!("salida JSON de pg-schema-diff no reconocida: {error}"))?;
    let statements = &plan["statements"];
    let converged = statements.is_null() || statements.as_array().is_some_and(Vec::is_empty);
    if !converged {
        return Err(format!(
            "schema.sql no converge: tras aplicarlo, pg-schema-diff sigue proponiendo cambios. \
             Algún objeto no se representa de forma estable; reescribirlo en schema.sql.\n{}",
            serde_json::to_string_pretty(statements).unwrap()
        ));
    }
    Ok(())
}

#[test]
#[ignore = "requiere TEST_DATABASE_URL (PostgreSQL 18 desechable) y cornucopia"]
fn tooling_cornucopia_is_up_to_date() {
    let server = server_url(&test_database_url());
    let generated = tempdir();
    let destination = generated.join("database");

    let output = run(Command::new(tool("CORNUCOPIA", "cornucopia"))
        .current_dir(root())
        .args(["fresh", "--url", &server, "--destination"])
        .arg(&destination)
        .arg("sql/schema/schema.sql"))
    .unwrap_or_else(|message| panic!("{message}"));
    assert!(
        output.status.success(),
        "cornucopia fresh falló (¿SQL inválido contra el esquema?):\n{}",
        stderr(&output)
    );

    let expected = root().join("crates/database");
    let differences = compare_dirs(&expected, &destination);
    let _ = fs::remove_dir_all(&generated);
    assert!(
        differences.is_empty(),
        "crates/database no coincide con lo que genera Cornucopia. Regenerar con \
         `cornucopia fresh --url <servidor> sql/schema/schema.sql` y no editar el crate a mano \
         (docs/ai/database-schema.md).\n{}",
        differences.join("\n")
    );
}

/// Diferencias entre dos árboles, ignorando `target/` y `Cargo.lock`.
fn compare_dirs(expected: &Path, actual: &Path) -> Vec<String> {
    let expected_files = files(expected);
    let actual_files = files(actual);
    let mut differences = Vec::new();
    for file in &expected_files {
        if !actual_files.contains(file) {
            differences.push(format!("- sobra en crates/database: {}", file.display()));
        } else if fs::read(expected.join(file)).unwrap() != fs::read(actual.join(file)).unwrap() {
            differences.push(format!("- distinto: {}", file.display()));
        }
    }
    for file in &actual_files {
        if !expected_files.contains(file) {
            differences.push(format!("- falta en crates/database: {}", file.display()));
        }
    }
    differences
}

fn files(dir: &Path) -> Vec<PathBuf> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            if path.is_dir() {
                if name != "target" {
                    walk(base, &path, out);
                }
            } else if name != "Cargo.lock" {
                out.push(path.strip_prefix(base).unwrap().to_path_buf());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn run(command: &mut Command) -> Result<Output, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    // No se formatea `command`: sus argumentos incluyen la URL con credenciales.
    command.output().map_err(|error| {
        format!("no se pudo ejecutar `{program}`: {error}. Instalarlo o indicar su ruta con la variable correspondiente.")
    })
}

fn stderr(output: &Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr);
    if text.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        text.into_owned()
    }
}

fn tool(variable: &str, default: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| default.to_owned())
}

fn test_database_url() -> String {
    std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL es obligatoria para esta prueba")
}

/// Sustituye el nombre de base de la URL, conservando credenciales y parámetros.
fn with_database(url: &str, database: &str) -> String {
    let (base, query) = url
        .split_once('?')
        .map_or((url, None), |(b, q)| (b, Some(q)));
    let server = server_url(base);
    match query {
        Some(query) => format!("{server}/{database}?{query}"),
        None => format!("{server}/{database}"),
    }
}

/// URL sin nombre de base ni parámetros, como la pide `cornucopia --url`.
fn server_url(url: &str) -> String {
    let url = url.split('?').next().unwrap();
    let authority_start = url.find("://").map_or(0, |index| index + 3);
    match url[authority_start..].find('/') {
        Some(slash) => url[..authority_start + slash].to_owned(),
        None => url.to_owned(),
    }
}

fn tempdir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wx-cornucopia-check-{}", unique_suffix()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Sufijo único para la base y el directorio temporales.
fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{}_{nanos}", std::process::id())
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn urls_keep_credentials_and_parameters() {
    assert_eq!(
        with_database("postgres://u:p@h:5432/postgres?sslmode=require", "tmp"),
        "postgres://u:p@h:5432/tmp?sslmode=require"
    );
    assert_eq!(
        server_url("postgres://u:p@h:5432/postgres"),
        "postgres://u:p@h:5432"
    );
    assert_eq!(server_url("postgres://u:p@h:5432"), "postgres://u:p@h:5432");
}
