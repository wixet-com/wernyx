# 0003 — English for code and documentation

- **Status:** accepted; replaces the previous rule of Spanish messages in the errors guide
- **Date:** 2026-12-03
- **Affected guides:** [errors](../errors.md), [metrics](../metrics.md) ("Description"), all guides in `docs/`, `README.md`, `CHANGELOG.md`, `AGENTS.md`, `CONTRIBUTING.md`

## Context

`wernyx` is going to be published openly. Until now everything was in Spanish: comments, rustdoc, log messages, error texts, the `message` of HTTP responses, the guides and the markdown files. The errors guide stated it that way: `message` is a fixed Spanish text and the stable contract is `code`.

In an open project, the code, errors, logs and documentation are read by people who do not speak Spanish, and in Rust the error texts of dependencies already arrive in English: a cause chain mixed both languages. The rustdoc combined the API with the guides of `wernyx::guides`, so translating only the code would have left the documentation in two languages.

## Decision

1. **Everything in the repository, in English:** comments and rustdoc, log messages, error texts (`Display` of `wernyx::Error`, `ConfigError`, `TransactionError`), the `message` of HTTP responses and of the MCP server, metric descriptions, test messages, `justfile` and hooks, and also the guides (`docs/`), the decision records and the markdown files (`README.md`, `CHANGELOG.md`, `AGENTS.md`, `CONTRIBUTING.md`). Commit messages, pull requests, issues and review comments too.
2. **The contract is still `code`.** `message` is a fixed text to display or log, without translation or configuration. A client in another language translates from `code`.
3. **Test data in other languages** ("Ana García", "Álvaro") is kept where the text itself is what is tested: Unicode, normalization, trimming.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep Spanish | Hinders adoption and external contributions, and mixes languages with the dependencies' errors |
| Translatable messages based on `Accept-Language` | A lot of surface (catalogs, negotiation, tests) for a text that is not the contract: `code` already allows translating in the client |
| Per-application configurable messages | Already rejected before: it opens the door to including received values or row data in `message` |
| Translate the code now and the guides in a later step | It would leave the rustdoc and the repository in two languages in the meantime, and the guides are part of the published package |

## Consequences

- Breaking change for clients that compare `message` and for alarms or filters that look for Spanish log texts; it is in the CHANGELOG with how to migrate.
- The guides in `wernyx::guides` are in English, like the rest of the rustdoc: the published documentation uses a single language.
- The reference application (then `wx-api-example`, now in `wernyx-starter`) follows the same rule: its code, messages (`Conflict { message }`, OpenAPI descriptions) and documentation are in English, so its responses do not mix the core's English errors with its own in another language.
