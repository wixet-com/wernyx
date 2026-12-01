//! Reglas de `AGENTS.md` comprobadas automáticamente sobre el código de la biblioteca.

use std::{fs, path::Path};

/// La configuración desde código entra por `Components::*_with`: `set_var`/`remove_var` son
/// `unsafe` en Rust 2024 y no son seguros con los hilos de Tokio ya creados.
#[test]
fn the_library_does_not_patch_the_environment() {
    let mut violations = Vec::new();
    visit(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut |file, source| {
            for call in ["set_var(", "remove_var("] {
                if source.contains(call) {
                    violations.push(format!("{}: usa {call}…)", file.display()));
                }
            }
        },
    );
    assert!(
        violations.is_empty(),
        "configurar con Components::database_with / cursors_with, nunca modificando el entorno \
         (guides::components, «Configuración desde código»):\n{}",
        violations.join("\n")
    );
}

fn visit(dir: &Path, check: &mut dyn FnMut(&Path, &str)) {
    for entry in fs::read_dir(dir).expect("leer src/") {
        let path = entry.expect("entrada de src/").path();
        if path.is_dir() {
            visit(&path, check);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            check(
                &path,
                &fs::read_to_string(&path).expect("leer un archivo de src/"),
            );
        }
    }
}
