//! `AGENTS.md` rules checked automatically against the library code.

use std::{fs, path::Path};

/// Configuration from code goes through `Components::*_with`: `set_var`/`remove_var` are
/// `unsafe` in Rust 2024 and are not safe once Tokio threads have been created.
#[test]
fn the_library_does_not_patch_the_environment() {
    let mut violations = Vec::new();
    visit(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut |file, source| {
            for call in ["set_var(", "remove_var("] {
                if source.contains(call) {
                    violations.push(format!("{}: uses {call}…)", file.display()));
                }
            }
        },
    );
    assert!(
        violations.is_empty(),
        "configure with Components::database_with / cursors_with, never by changing the environment \
         (guides::components, «Configuration from code»):\n{}",
        violations.join("\n")
    );
}

fn visit(dir: &Path, check: &mut dyn FnMut(&Path, &str)) {
    for entry in fs::read_dir(dir).expect("read src/") {
        let path = entry.expect("src/ entry").path();
        if path.is_dir() {
            visit(&path, check);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            check(
                &path,
                &fs::read_to_string(&path).expect("read a file in src/"),
            );
        }
    }
}
