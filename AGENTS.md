# AGENTS.md

Rules for any coding agent working in this repository. Read this file, then the whole issue, before writing code.

## Project

- Cargo workspace: one crate per homelab tool, under `crates/`.
- `crates/notif`: library + `notif` binary that sends alerts to Telegram.
- `crates/smart-scan`: warns when a disk starts to fail, from the output of `smartctl`.
- `crates/telescreen`: watches temperatures and memory all day. Must stay tiny: no dependency beyond those listed in its issues.
- `crates/minitrue`: files films and series into the Jellyfin library. Never guesses a title, never overwrites a file.
- Work is driven by GitHub issues. The issue's **Implementation spec** section is the source of truth.

## Environment (newer than your training data, trust this list)

- Rust **1.100**, edition **2024**, resolver 3.
- `std::env::set_var` and `remove_var` are `unsafe` in edition 2024. Never call them, in code or in tests:
  pass values as parameters instead (e.g. a function that takes a lookup closure).
- Use exactly the dependency lines given in the issue. Known current versions:
  - `thiserror = "2"`
  - `serde = { version = "1", features = ["derive"] }`
  - `reqwest = { version = "0.13", default-features = false, features = ["blocking", "json", "rustls"] }`
    (the TLS feature is named `rustls`, **not** `rustls-tls`)
  - `serde_json = "1"`, `clap = { version = "4", features = ["derive"] }`, `gethostname = "1"`
  - `mockito = "1"` (dev-dependency; its sync API `mockito::Server::new()` must not run inside a tokio runtime)
- When a `reqwest::Error` can end up in an error message, call `.without_url()` on it:
  Telegram URLs contain the bot token.

## How to work on an issue

1. Branch from `main`: `<type>/<issue-number>-<short-name>`, e.g. `feat/2-notification-types`.
2. Create or modify **only** the files listed in the issue. Exception: `Cargo.lock`, updated by cargo itself
   when a dependency is added; commit it, never edit it by hand.
3. **Never add a dependency** that the issue does not list.
4. Write one test per row of the issue's test table, named after what it checks.
5. If something cannot be done as specified, **stop and explain why**. Never weaken or delete a test,
   and never add `#[allow(...)]` to silence a warning.

## Definition of done

All three commands pass from the repository root:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Code rules

- Library code: no `unwrap()`, `expect()`, `panic!`, `todo!` or `println!`. Return errors instead.
  (`unwrap()` is fine in tests.)
- One error type per crate, built with `thiserror`. Error messages are lowercase, without trailing period.
- Every public item has a `///` doc comment.
- No `unsafe`.
- Everything in English: code, comments, docs, commit messages.
  One exception: the alert texts sent to Telegram are in French, exactly as written in the issue.

## Tests

- Unit tests live in the same file, in a `#[cfg(test)] mod tests` module.
- Integration tests live in `crates/<crate>/tests/`.
- Tests never use the network and never read or modify real environment variables.

## Git

- Conventional Commits: `feat(notif): ...`, `fix(notif): ...`, `test(notif): ...`, `ci: ...`, `docs: ...`.
- The pull request description contains `Closes #<issue-number>`.
- No AI attribution anywhere: no `Co-Authored-By` trailer, no "generated with" line.
