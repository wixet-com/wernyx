# 0004 — aws-lc-rs as the TLS provider for PostgreSQL

- **Status:** accepted
- **Date:** 2026-12-04
- **Affected guides:** [configuration](../configuration.md) (`DATABASE_URL` with `sslmode=require`)

## Context

The change is a security measure. Traffic encrypted today with classical key exchange (X25519, ECDH on P-256/P-384) can be recorded now and decrypted once a sufficiently capable quantum computer exists ("harvest now, decrypt later"). Database traffic carries personal data and credentials with a long useful life, so it is exposed to that threat even if such a computer is years away. NIST standardized the ML-KEM key exchange in 2024 (FIPS 203) and its transition plan (NIST IR 8547, draft) deprecates quantum-vulnerable key exchange from 2030 and disallows it from 2035, and NIST, the NSA (CNSA 2.0) and the EU's coordinated post-quantum roadmap recommend starting the migration of key exchange now, using hybrid groups that combine a classical and a post-quantum algorithm.

The PostgreSQL connection with `sslmode=require` uses rustls with an explicitly selected crypto provider, so it does not depend on which provider another dependency installs globally. Until now it was `ring`. rustls 0.23.48 deprecated `rustls::crypto::ring::default_provider` because `ring` has no post-quantum algorithms, so it cannot follow that recommendation; rustls's default provider is `aws-lc-rs`.

`aws-lc-rs` was already compiled in most builds: `reqwest`, used by the JWT verifier (`auth-*` features) and by the OTLP exporter (`otel`), enables it in rustls. Those builds compiled both providers.

## Decision

1. **PostgreSQL TLS uses `rustls::crypto::aws_lc_rs::default_provider()`**, still selected explicitly. The `rustls` dependency enables `aws_lc_rs` instead of `ring`.
2. **Post-quantum key exchange first:** the provider offers the hybrid `X25519MLKEM768` group first, and falls back to classical groups (X25519, P-256, P-384) when the server does not support it. Certificate validation (`webpki-roots`, host name) does not change. The hybrid group stays at least as strong as X25519 alone if ML-KEM turns out to be weak.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep `ring` and silence the deprecation | A provider without a post-quantum path, deprecated upstream, and two crypto libraries in most builds |
| Choose the provider with a feature | Two code paths to test for the same behaviour, and features would have to be mutually exclusive, which breaks the additive-features rule |
| Use the globally installed provider | Depends on which dependency installs one first; the explicit choice was made to avoid that |

## Consequences

- A single crypto library in the dependency tree; `ring` is no longer compiled.
- Building `wernyx` needs a C compiler for `aws-lc-sys` in every feature combination (before, only with `auth-*` or `otel`). Cross-compiling for Lambda with `cargo lambda` (Zig) works; a minimal Docker image needs `build-essential` or equivalent.
- The post-quantum group is only negotiated when the server offers it too: PostgreSQL 18 or later, built with OpenSSL 3.5 or later, with `ssl_groups` listing it (for example `ssl_groups = 'X25519MLKEM768:X25519:prime256v1'`). PostgreSQL 18's default (`X25519:prime256v1`) does not include it, and earlier versions accept a single curve (`ssl_ecdh_curve`). Then the connection negotiates `X25519MLKEM768`, which protects recorded traffic against future decryption; the handshake is slightly larger.
- Otherwise the connection falls back to a classical group and has no post-quantum protection. Getting it is a server change (version, TLS library, `ssl_groups`), not a `wernyx` change; managed services depend on what the provider allows.
- Authentication (certificate signatures) stays classical. That is not exposed to recorded traffic: forging a signature requires a quantum computer at connection time, and post-quantum certificates are not yet issued by public CAs.
