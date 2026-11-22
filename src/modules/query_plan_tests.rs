//! Comprueba el plan genérico de todas las consultas `--! list_*` de `sql/queries/`.
//! TEST_DATABASE_URL=postgres://... cargo test postgres_list_query_plans -- --ignored
//!
//! Las sentencias preparadas pueden ejecutarse con un plan genérico, sin conocer los valores.
//! Cada listado debe seguir una de las plantillas de `wx_api::guides::pagination`:
//!
//! - Estable (filtros en un ámbito indexado): la posición del cursor llega al índice
//!   (`Index Cond`), la rama sin cursor se descarta con un `One-Time Filter` y el orden sale
//!   del índice, sin `Sort` ni recorridos completos de la tabla.
//! - Búsqueda híbrida (consultas con `:scan_budget`): el recorrido rápido (`CTE fast`) cumple
//!   lo anterior; el respaldo (`CTE matches`) usa un índice `*_trgm_idx`; sin recorridos
//!   completos ni workers paralelos, cuyo arranque se pagaría aunque la rama no se ejecute.

use std::collections::HashMap;

use anyhow::{Context, bail, ensure};
use serde_json::Value;
use tokio_postgres::{Client, NoTls, SimpleQueryMessage};

/// Consulta de listado con sus parámetros nombrados sustituidos por `$n`, como hace Cornucopia.
struct ListQuery {
    name: String,
    sql: String,
    after_id: usize,
    hybrid: bool,
}

fn list_queries() -> anyhow::Result<Vec<ListQuery>> {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/sql/queries");
    let mut files = std::fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    files.sort();
    let mut queries = Vec::new();
    for file in files
        .iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "sql"))
    {
        let content = std::fs::read_to_string(file)?;
        for block in content.split("--! ").skip(1) {
            let (header, body) = block.split_once('\n').context("Consulta sin cuerpo")?;
            let name = header.split_whitespace().next().unwrap_or_default();
            if !name.starts_with("list_") {
                continue;
            }
            let body = body
                .lines()
                .filter(|line| !line.trim_start().starts_with("--"))
                .collect::<Vec<_>>()
                .join("\n");
            let (sql, parameters) = positional(&body);
            let after_id = *parameters
                .get("after_id")
                .with_context(|| format!("{name}: el listado no usa :after_id"))?;
            queries.push(ListQuery {
                name: name.to_owned(),
                sql,
                after_id,
                hybrid: parameters.contains_key("scan_budget"),
            });
        }
    }
    Ok(queries)
}

/// Sustituye `:nombre` por `$n` en orden de primera aparición, sin tocar los casts `::tipo`.
fn positional(sql: &str) -> (String, HashMap<String, usize>) {
    let chars = sql.chars().collect::<Vec<_>>();
    let mut parameters = HashMap::new();
    let mut output = String::with_capacity(sql.len());
    let mut index = 0;
    while index < chars.len() {
        let is_parameter = chars[index] == ':'
            && (index == 0 || chars[index - 1] != ':')
            && chars
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_lowercase() || *next == '_');
        if !is_parameter {
            output.push(chars[index]);
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut end = start;
        while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '_') {
            end += 1;
        }
        let name = chars[start..end].iter().collect::<String>();
        let next = parameters.len() + 1;
        let position = *parameters.entry(name).or_insert(next);
        output.push_str(&format!("${position}"));
        index = end;
    }
    (output, parameters)
}

fn nodes<'a>(plan: &'a Value, found: &mut Vec<&'a Value>) {
    found.push(plan);
    for child in plan["Plans"].as_array().into_iter().flatten() {
        nodes(child, found);
    }
}

async fn generic_plan(client: &Client, sql: &str) -> anyhow::Result<Value> {
    let explain = format!("EXPLAIN (GENERIC_PLAN, FORMAT JSON) {sql}");
    for message in client.simple_query(&explain).await? {
        if let SimpleQueryMessage::Row(row) = message {
            let json: Value = serde_json::from_str(row.get(0).context("EXPLAIN vacío")?)?;
            return Ok(json[0]["Plan"].clone());
        }
    }
    bail!("EXPLAIN no devolvió filas")
}

/// Subárbol de la CTE `name` dentro del plan.
fn cte<'a>(all: &[&'a Value], name: &str) -> Vec<&'a Value> {
    let label = format!("CTE {name}");
    let mut found = Vec::new();
    if let Some(root) = all
        .iter()
        .find(|node| node["Subplan Name"].as_str() == Some(label.as_str()))
    {
        nodes(root, &mut found);
    }
    found
}

fn reaches_index(all: &[&Value], after_id: usize) -> bool {
    let after = format!("${after_id}");
    all.iter().any(|node| {
        node["Index Cond"]
            .as_str()
            .is_some_and(|condition| condition.contains(&after))
    })
}

fn check_hybrid(query: &ListQuery, all: &[&Value]) -> anyhow::Result<()> {
    let name = &query.name;
    for node in all {
        let kind = node["Node Type"].as_str().unwrap_or_default();
        ensure!(
            kind != "Seq Scan",
            "{name}: el plan recorre la tabla entera"
        );
        ensure!(
            !matches!(kind, "Gather" | "Gather Merge"),
            "{name}: el plan lanza workers paralelos"
        );
    }
    let fast = cte(all, "fast");
    ensure!(!fast.is_empty(), "{name}: falta la CTE fast");
    for node in &fast {
        let kind = node["Node Type"].as_str().unwrap_or_default();
        ensure!(
            !matches!(kind, "Sort" | "Incremental Sort" | "Bitmap Heap Scan"),
            "{name}: el recorrido rápido no sigue el índice ordenado ({kind})"
        );
    }
    ensure!(
        reaches_index(&fast, query.after_id),
        "{name}: la posición del cursor no llega al índice en la CTE fast"
    );
    let gates = fast
        .iter()
        .filter(|node| node.get("One-Time Filter").is_some())
        .count();
    ensure!(
        gates >= 2,
        "{name}: faltan las dos ramas condicionadas por :has_after en la CTE fast"
    );
    let trigram = cte(all, "matches").iter().any(|node| {
        node["Node Type"] == "Bitmap Index Scan"
            && node["Index Name"]
                .as_str()
                .is_some_and(|index| index.ends_with("_trgm_idx"))
    });
    ensure!(
        trigram,
        "{name}: el respaldo (CTE matches) no usa un índice *_trgm_idx"
    );
    Ok(())
}

fn check(query: &ListQuery, plan: &Value) -> anyhow::Result<()> {
    let mut all = Vec::new();
    nodes(plan, &mut all);
    if query.hybrid {
        return check_hybrid(query, &all);
    }
    let name = &query.name;
    for node in &all {
        let kind = node["Node Type"].as_str().unwrap_or_default();
        ensure!(
            !matches!(kind, "Sort" | "Incremental Sort"),
            "{name}: el plan ordena filas en lugar de usar el índice"
        );
        ensure!(
            !matches!(kind, "Seq Scan" | "Bitmap Heap Scan"),
            "{name}: el plan no recorre el índice en orden ({kind})"
        );
    }
    let gates = all
        .iter()
        .filter(|node| node.get("One-Time Filter").is_some())
        .count();
    ensure!(
        gates >= 2,
        "{name}: faltan las dos ramas condicionadas por :has_after"
    );
    ensure!(
        reaches_index(&all, query.after_id),
        "{name}: la posición del cursor no llega al índice como Index Cond"
    );
    Ok(())
}

#[test]
fn positional_parameters_follow_cornucopia_order() {
    let (sql, parameters) = positional("WHERE a = :x AND b::text = :y::text OR c = :x");
    assert_eq!(sql, "WHERE a = $1 AND b::text = $2::text OR c = $1");
    assert_eq!(parameters["y"], 2);
}

#[tokio::test]
#[ignore = "Requiere TEST_DATABASE_URL de PostgreSQL 18 y permiso CREATE SCHEMA"]
async fn postgres_list_query_plans() -> anyhow::Result<()> {
    let queries = list_queries()?;
    ensure!(!queries.is_empty(), "No se encontraron consultas list_*");

    let url = std::env::var("TEST_DATABASE_URL").context("Define TEST_DATABASE_URL")?;
    let (admin, connection) = tokio_postgres::connect(&url, NoTls).await?;
    let task = tokio::spawn(connection);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let schema = format!("plans_test_{unique}");
    admin
        .batch_execute(&format!("CREATE SCHEMA {schema}"))
        .await?;
    let result = async {
        admin
            .batch_execute(&format!("SET search_path = {schema}"))
            .await?;
        admin
            .batch_execute(include_str!("../../sql/schema/schema.sql"))
            .await?;
        // Volumen suficiente para que el planner elija como en una tabla real.
        admin
            .batch_execute(
                "INSERT INTO users (first_name, last_name)
                 SELECT 'nombre ' || (g % 5000), 'apellido ' || (g % 3000)
                 FROM generate_series(1, 50000) g;
                 INSERT INTO products (user_id, name, description)
                 SELECT u.id, 'producto ' || g, ''
                 FROM (SELECT id FROM users ORDER BY id LIMIT 20) u, generate_series(1, 2500) g;
                 ANALYZE users; ANALYZE products;",
            )
            .await?;
        let mut failures = Vec::new();
        for query in &queries {
            let plan = generic_plan(&admin, &query.sql)
                .await
                .with_context(|| format!("{}: EXPLAIN falló", query.name))?;
            if let Err(error) = check(query, &plan) {
                failures.push(format!("{error}\n{plan:#}"));
            }
        }
        ensure!(failures.is_empty(), "{}", failures.join("\n\n"));
        Ok(())
    }
    .await;
    let cleanup = admin
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await;
    drop(admin);
    task.await??;
    cleanup?;
    result
}
