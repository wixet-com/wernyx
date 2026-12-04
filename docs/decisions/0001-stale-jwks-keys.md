# 0001 — Stale JWKS keys when the issuer does not respond

- **Status:** accepted
- **Date:** 2026-12-03
- **Affected guides:** [authentication](../authentication.md) ("Limits and cache"), [configuration](../configuration.md) ("JWT verifier")

## Context

The JWT verifier downloads the issuer's public keys (JWKS) and caches them for `AUTH_JWKS_CACHE_SECONDS` (300 s by default). Until now, an expired cache that could not be refreshed was not used: if the issuer (Cognito, Better Auth) stopped responding for more than five minutes, **every** authenticated request responded `503`, even if the tokens were signed with keys the API already knew and that had not changed.

In addition, the refresh happened on the first request that found the cache expired, which paid the latency of the download.

A down issuer does not make already issued tokens invalid: the issuer revokes nothing by going down. What changes is that the API cannot know whether the issuer withdrew a key.

## Decision

1. **Bounded margin with stale keys.** If the refresh fails, the known keys keep being used for up to `AUTH_JWKS_MAX_STALE_SECONDS` after the cache expires: 3600 s by default, at most 86 400 s, and `0` to never use them. After that margin, `503` as before.
2. **Only known keys.** A `kid` that was not in the cache is never accepted while the issuer is down: it responds `503`. The margin protects existing tokens; it does not widen what is accepted.
3. **Withdrawals win.** If a successful refresh no longer publishes a key, its tokens are rejected from that moment, even if the margin has not elapsed.
4. **Background refresh outside Lambda.** With the HTTP runtime, a task renews the JWKS at 80 % of the cache lifetime and retries every 30 s if it fails; requests do not wait for the download. With a stale key and a refresh already in progress, the request uses the stale key instead of waiting.
5. **Lambda without a task.** The Lambda environment is frozen between invocations, so a background task would not make progress. There, the request that finds the cache expired refreshes it, with the same margin if it fails.

## Rejected alternatives

| Alternative | Why not |
|---|---|
| Keep the strict failure (expired cache = `503`) | Turns a brief issuer outage into a full API outage, without gaining security against already issued tokens. Still available with `AUTH_JWKS_MAX_STALE_SECONDS=0` |
| Use stale keys without a limit | A key withdrawn due to compromise while the issuer is down would be accepted indefinitely |
| Raise `AUTH_JWKS_CACHE_SECONDS` | Also delays detection of new and withdrawn keys while the issuer is healthy, which is the normal case |
| Store the JWKS on disk or in the deployment | Adds state and a key distribution channel; a cold start would still need to trust a copy of unknown age |
| Accept an unknown `kid` without verifying it against the issuer | Equivalent to not verifying the signature |

## Consequences

- During the margin, a key the issuer withdrew while it was not responding is still accepted. If the issuer rotates keys due to compromise, reduce the margin or use `0`. Planned rotations are not affected: the issuer publishes the new key before using it.
- Startup still requires a downloadable JWKS: on a cold start (or a new Lambda) with the issuer down, startup fails. The margin only protects processes that already knew the keys.
- Each failed refresh logs a `WARN` "Could not refresh the JWKS": an alarm on it is advisable, because the API may be running on stale keys without clients noticing.
- A `JwtProvider` built by hand in `build_app` has no refresh task unless it calls `JwtProvider::spawn_key_refresh`.
