# wx-api checks. `just` with no arguments lists the recipes.
#
# Tools: cargo-hack, cargo-semver-checks and cargo-deny (`cargo install --locked cargo-hack
# cargo-semver-checks cargo-deny`), rustup, and Docker for `test-postgres`.

set shell := ["bash", "-euo", "pipefail", "-c"]

# MSRV declared in Cargo.toml.
msrv := `sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml`
version := `sed -n '0,/^version = "\(.*\)"$/s//\1/p' Cargo.toml`

default:
    @just --list

# Enables the versioned hooks in .githooks (once per clone).
hooks:
    git config core.hooksPath .githooks

# Checks the authorship policy (CONTRIBUTING.md) on the commits of the current branch.
authorship:
    #!/usr/bin/env bash
    set -euo pipefail
    message=$(mktemp)
    trap 'rm -f "$message"' EXIT
    for commit in $(git rev-list HEAD); do
        git log -1 --format=%B "$commit" > "$message"
        AUTHOR_IDENT=$(git log -1 --format='%an <%ae>' "$commit") \
        COMMITTER_IDENT=$(git log -1 --format='%cn <%ce>' "$commit") \
            .githooks/commit-msg "$message" || { echo "in commit $commit" >&2; exit 1; }
    done
    echo "Authorship policy: $(git rev-list --count HEAD) commits OK"

# Formatting, clippy (with and without features) and tests without PostgreSQL.
check:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --all-features

# Clippy on every feature combination (features must be additive).
features:
    cargo hack clippy -p wx-api --feature-powerset --exclude-features default --no-dev-deps -- -D warnings

# Tests with the MSRV (installs the toolchain if missing).
msrv:
    rustup toolchain install {{msrv}} --profile minimal
    cargo +{{msrv}} test --workspace --all-features

# Rustdoc without warnings (private items included) and packaging of wx-api.
docs:
    #!/usr/bin/env bash
    set -euo pipefail
    RUSTDOCFLAGS="-D warnings" cargo doc -p wx-api -p wx-api-macros --all-features --no-deps
    RUSTDOCFLAGS="-D warnings" cargo doc -p wx-api -p wx-api-macros --all-features --no-deps --document-private-items
    cargo package -p wx-api-macros --allow-dirty --no-verify
    # With `publish = false`, cargo cannot package wx-api without wx-api-macros in a registry:
    # check its file list instead, including every file embedded with `include_str!("../…")`.
    files=$(cargo package -p wx-api --allow-dirty --list)
    for embedded in $(grep -rhoP 'include_str!\("\.\./\K[^"]+' src); do
        grep -qxF "$embedded" <<< "$files" || { echo "src embeds $embedded, which is not packaged"; exit 1; }
    done
    echo "wx-api package: $(wc -l <<< "$files") files, every embedded document included"

# Public API of wx-api against the previous version (by default, the latest wx-api-v* tag).
semver baseline=`git describe --tags --match 'wx-api-v*' --abbrev=0 2>/dev/null || true`:
    @test -n "{{baseline}}" || { echo "No wx-api-v* tag: tag the previous version or use 'just semver <commit>'"; exit 1; }
    cargo semver-checks -p wx-api --baseline-rev {{baseline}}

# pg-schema-diff and cornucopia are looked up in PATH or in PG_SCHEMA_DIFF / CORNUCOPIA.
# Ignored tests against a disposable PostgreSQL 18 in Docker, removed when done.
test-postgres port="55418":
    #!/usr/bin/env bash
    set -euo pipefail
    name="wx-api-pg18-$$"
    docker run -d --rm --name "$name" -e POSTGRES_PASSWORD=postgres -p "{{port}}:5432" postgres:18 > /dev/null
    trap 'docker stop "$name" > /dev/null' EXIT
    # The image starts a temporary server for initdb: wait for the second «ready».
    for _ in $(seq 60); do
        ready=$(docker logs "$name" 2>&1 | grep -c 'ready to accept connections' || true)
        [ "$ready" -ge 2 ] && break
        sleep 1
    done
    [ "$ready" -ge 2 ] || { echo "PostgreSQL did not start within 60 s"; exit 1; }
    TEST_DATABASE_URL="postgres://postgres:postgres@localhost:{{port}}/postgres" \
        cargo test --workspace --all-features --lib --tests -- --ignored

# The CHANGELOG has a dated section for the version in Cargo.toml.
changelog:
    @grep -Eq '^## \[{{version}}\] - [0-9]{4}-[0-9]{2}-[0-9]{2}$' CHANGELOG.md \
        || { echo "CHANGELOG lacks '## [{{version}}] - YYYY-MM-DD': rename \"Unreleased\" when releasing"; exit 1; }
    @echo "CHANGELOG has the {{version}} section"

# Dependency advisories (RustSec) and licenses, with deny.toml.
deny:
    cargo deny --all-features check advisories licenses

# Everything, before tagging wx-api-v<version>.
release-check: authorship check features msrv docs semver deny test-postgres changelog
    @echo "wx-api {{version}} ready: tag with 'git tag wx-api-v{{version}}'"
