# Contributing

## Language

Everything in the repository is written in English: code, comments, messages, documentation and markdown. So are commit messages, pull requests, issues and review comments. Test data may be in another language when the text itself is what is tested (Unicode, normalization). The decision is in wx-api's `docs/decisions/0003-english-texts.md`, which this repository follows.

## Authorship and responsibility

Whoever makes a commit and pushes it is its author and the sole person responsible for it, whether it was written by hand or with the help of tools. AI is a tool, like the editor, the compiler or the linter: it is not an author, co-author or reviewer.

- **No attribution to AI.** Forbidden in commits, pull requests, issues and comments: `Co-Authored-By` or `Generated-by` trailers that name an AI, "Generated with…" lines and any other mention that presents it as an author.
- **No actions on behalf of AI.** An AI, a bot or an AI app (GitHub App, service account) must not create commits, pull requests, issues, reviews or comments with its own identity.
- **Review before sending.** Before committing, the author reviews and understands every change, and answers for it as if they had written it by hand. If they use an agent to prepare the commit or the push, it does so at their request, with their git identity and after they have seen the change.

The rules for coding agents are in "Authorship" in [`AGENTS.md`](AGENTS.md).

### Check

After cloning, run `just hooks` once: it enables the `.githooks/commit-msg` hook, which rejects the commit if its message attributes the change to an AI or if the author or committer is an AI or a bot. `Co-Authored-By` between people is still allowed. `just authorship` applies the same check to every commit on the branch, and is part of `just release-check`.

A local hook can be skipped with `git commit --no-verify`: do not do it. If an assistant or a bot appears that the list does not recognize, add it to the `ai` variable of the hook.

## License of contributions

The project is licensed under `MIT OR Apache-2.0` (see the README). Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
