# Comprobaciones del workspace. `just` sin argumentos lista las recetas.
#
# Herramientas: cargo-hack y cargo-semver-checks (`cargo install --locked cargo-hack
# cargo-semver-checks`), rustup, y Docker para `test-postgres`.

set shell := ["bash", "-euo", "pipefail", "-c"]

# MSRV declarada en crates/wx-api/Cargo.toml.
msrv := `sed -n 's/^rust-version = "\(.*\)"$/\1/p' crates/wx-api/Cargo.toml`
version := `sed -n '0,/^version = "\(.*\)"$/s//\1/p' crates/wx-api/Cargo.toml`

default:
    @just --list

# Activa los hooks versionados de .githooks (una vez por clon).
hooks:
    git config core.hooksPath .githooks

# Comprueba la política de autoría (CONTRIBUTING.md) en los commits de la rama actual.
authorship:
    #!/usr/bin/env bash
    set -euo pipefail
    message=$(mktemp)
    trap 'rm -f "$message"' EXIT
    for commit in $(git rev-list HEAD); do
        git log -1 --format=%B "$commit" > "$message"
        AUTHOR_IDENT=$(git log -1 --format='%an <%ae>' "$commit") \
        COMMITTER_IDENT=$(git log -1 --format='%cn <%ce>' "$commit") \
            .githooks/commit-msg "$message" || { echo "en el commit $commit" >&2; exit 1; }
    done
    echo "Política de autoría: $(git rev-list --count HEAD) commits correctos."

# Formato, clippy (con y sin features) y pruebas sin PostgreSQL.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --all-features

# Clippy en cada combinación de features de wx-api y en cada feature de la aplicación.
features:
    cargo hack clippy -p wx-api --feature-powerset --exclude-features default --no-dev-deps -- -D warnings
    cargo hack clippy -p prueba_axum --each-feature --exclude-features default --all-targets -- -D warnings

# Pruebas con la MSRV (instala el toolchain si falta).
msrv:
    rustup toolchain install {{msrv}} --profile minimal
    cargo +{{msrv}} test --workspace --all-features

# Rustdoc sin avisos (también los elementos privados) y empaquetado de wx-api.
docs:
    RUSTDOCFLAGS="-D warnings" cargo doc -p wx-api --all-features --no-deps
    RUSTDOCFLAGS="-D warnings" cargo doc -p wx-api --all-features --no-deps --document-private-items
    cargo package -p wx-api --allow-dirty --no-verify

# API pública de wx-api frente a la versión anterior (por defecto, la última etiqueta wx-api-v*).
semver baseline=`git describe --tags --match 'wx-api-v*' --abbrev=0 2>/dev/null || true`:
    @test -n "{{baseline}}" || { echo "No hay etiqueta wx-api-v*: etiquetar la versión anterior o usar 'just semver <commit>'"; exit 1; }
    cargo semver-checks -p wx-api --baseline-rev {{baseline}}

# pg-schema-diff y cornucopia se buscan en PATH o en PG_SCHEMA_DIFF / CORNUCOPIA.
# Pruebas ignoradas contra un PostgreSQL 18 desechable en Docker, que se borra al terminar.
test-postgres port="55418":
    #!/usr/bin/env bash
    set -euo pipefail
    name="wx-api-pg18-$$"
    docker run -d --rm --name "$name" -e POSTGRES_PASSWORD=postgres -p "{{port}}:5432" postgres:18 > /dev/null
    trap 'docker stop "$name" > /dev/null' EXIT
    # La imagen arranca un servidor temporal para initdb: esperar al segundo «ready».
    for _ in $(seq 60); do
        ready=$(docker logs "$name" 2>&1 | grep -c 'ready to accept connections' || true)
        [ "$ready" -ge 2 ] && break
        sleep 1
    done
    [ "$ready" -ge 2 ] || { echo "PostgreSQL no arrancó en 60 s"; exit 1; }
    TEST_DATABASE_URL="postgres://postgres:postgres@localhost:{{port}}/postgres" \
        cargo test --workspace --all-features -- --ignored

# El CHANGELOG tiene una sección fechada para la versión de crates/wx-api/Cargo.toml.
changelog:
    @grep -Eq '^## \[{{version}}\] - [0-9]{4}-[0-9]{2}-[0-9]{2}$' crates/wx-api/CHANGELOG.md \
        || { echo "CHANGELOG sin '## [{{version}}] - AAAA-MM-DD': renombrar «Sin publicar» al publicar"; exit 1; }
    @echo "CHANGELOG con la sección de {{version}}"

# Todo, antes de etiquetar wx-api-v<versión>.
release-check: authorship check features msrv docs semver test-postgres changelog
    @echo "wx-api {{version}} lista: etiquetar con 'git tag wx-api-v{{version}}'"
