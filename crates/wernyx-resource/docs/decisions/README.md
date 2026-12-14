# Decision records

Decisions between reasonable alternatives (contract, security, compatibility) are recorded here before they are considered settled, with their context, the rejected alternatives and their consequences. The decisions of `wernyx` also apply: this crate builds on its public API, and its decision 0010 explains why this crate exists.

Format: `NNNN-title.md`, numbered in order and in English. A record is not rewritten when the decision changes: it is marked as "Superseded by NNNN" and a new one is created.

| Record | Status |
|---|---|
| [0001 — One function for a REST operation and its MCP tool](0001-operation-defined-once.md) | Accepted; input rule for routes with parameters superseded by 0002 |
| [0002 — Path parameters are arguments named after the route](0002-path-parameters-by-name.md) | Accepted |
| [0003 — Owned CRUD over one repository trait per operation](0003-owned-crud-over-operation-traits.md) | Accepted |
| [0004 — One contract test per owned resource, discovered from its router and tools](0004-owned-resource-contract.md) | Accepted |
| [0005 — A resource is declared once and its CRUD operations are generated](0005-resource-declared-once.md) | Accepted |
| [0006 — A singular resource: one item per user, keyed by the user](0006-singular-resource.md) | Accepted |
| [0007 — Nested collections: shallow, owned twice, restricted](0007-nested-resources.md) | Accepted |
