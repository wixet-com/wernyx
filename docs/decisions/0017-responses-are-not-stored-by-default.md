# 0017 — Responses are not stored by default

- **Status:** accepted
- **Date:** 2026-12-07
- **Affected guides:** [configuration](../configuration.md) («Observability, limits and health»)

## Context

The core sent no `Cache-Control`. Requests carry `Authorization: Bearer`, which standard shared caches do not store, and responses have no `Last-Modified`, so browsers do not cache them heuristically. That protection depends on every cache in front of the API following the rules. A CDN configured to cache everything, a corporate proxy, or a future endpoint that needs no credential could keep one user's data and serve it to another. A production-readiness review from the frontend raised it.

## Decision

1. A common layer adds `Cache-Control: no-store` to every response of the API and MCP routes and of `/openapi.json`, errors included (`401`, `422`, panic `500`, timeout `503`). It sits outside the panic and timeout layers so those responses carry it too.
2. A response that already has `Cache-Control` keeps it: a route that may be cached (a public catalogue, a static document) sets the header itself, with `Vary: Authorization` if the content depends on the user. There is no configuration switch.
3. CORS keeps its `Vary: Origin`; the core adds no other `Vary`.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Rely on `Authorization` making responses uncacheable | Correct for caches that follow RFC 9111, but a single misconfigured cache leaks user data; the header costs nothing |
| `private, no-cache` | Allows the browser to store responses on disk; with shared devices, `no-store` is the safer default for user data |
| An environment variable to disable it | A deployment could turn off a security default by mistake; a route that needs caching already decides it in code |
| Set it only on authenticated routes | A public route can become user-dependent later; failing closed is simpler |

## Consequences

- Every response carries one more header (17 bytes).
- Browsers revalidate nothing and store nothing: a client that wants an offline copy keeps it itself.
- The health probes (`/health`, `/health/ready`) are outside the common layers and do not get the header; they carry no user data.
