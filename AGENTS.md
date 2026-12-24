# Occtoo CLI

Rust CLI for the Occtoo platform, built on a client library that lives in the same workspace. These
rules apply to people and coding agents alike.

## Principles (important)

- Make the smallest change that reaches the goal. No new layers, flags, types or abstractions unasked.
- Keep code simple and obvious: a reader new to Rust should follow it top to bottom. No trait with one
  implementation, no generic with one type, no builder for a small struct, no function that only
  forwards to another, no macros beyond `derive`.
- Before adding a command, read a sibling command and copy its shape.
- A new dependency needs a reason that a few lines of `std` cannot meet. Dependency versions live
  only in the root `Cargo.toml` (`[workspace.dependencies]`), never in a crate's own manifest.
- Fix the reported error at the layer that owns it, not the code next to it.

## Layout

Two crates under `crates/`:

- `occtoo`: the client library. It talks to Occtoo over HTTP and nothing else: no terminal, no
  environment variables, no keychain, no files. Not published yet (`publish = false`), so its API
  may still change freely.
  - `src/auth.rs`: the sign-in service (device flow, client credentials, refresh).
  - `src/client.rs`: authenticated HTTP client for the API.
  - `src/<area>.rs`: one file per API area (`sources`, `applications`, `managed_tags`,
    `lifecycles`, `cards`, `segments`, `selections`, `relations`, `destinations`, `languages`,
    `assets`, `media`, `events`): its models and its calls.
  - `src/error.rs`: the one error type.
- `occtoo-cli`: the `occtoo` binary. Everything about the user's machine lives here.
  - `src/main.rs`: argument definitions (clap) and dispatch. No logic.
  - `src/commands/<noun>.rs`: one file per command noun (`occtoo <noun> <verb>`). The only place
    that talks to the terminal.
    When a noun grows past about a thousand lines, its arguments and dispatch stay there and a
    large verb moves to `src/commands/<noun>/<verb>.rs`.
  - `src/credentials.rs`: where the credential comes from, and the session in the OS keychain.
  - `src/input.rs`, `src/output.rs`: what commands share: JSON input and confirmation, tables and
    JSON output.
  - `src/rows.rs`: reads the rows of CSV, Excel and Avro files, for every command that takes one.
  - `src/import.rs`, `src/upload.rs`: the decisions behind those commands, without I/O: what a
    header and a cell mean, which file gets which key and values.
- `crates/<crate>/tests/`: tests that cross the process or HTTP boundary.

A feature that calls the Occtoo API goes into the library first, then the CLI calls it. The CLI
never builds an HTTP request itself.

## Commands

```bash
cargo run -- <args>                          # run the CLI
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

## Functional style

- Immutable by default. `let mut` only for a loop counter or accumulator that an iterator chain
  cannot express. Transform by returning a new value, never through a `&mut` parameter.
- Pure core, effects at the edge. A function either decides (builds a request, parses a response,
  picks a credential, formats output) or performs I/O (network, keychain, environment, clock,
  terminal), never both. Pure functions take what they need as arguments: the caller reads the
  environment variable or the clock and passes the value in.
- Chains are the pipe: iterator adapters, `Option` / `Result` combinators and postfix `.await?` read
  top to bottom, one step per line. Name an intermediate value only when the name adds meaning.
- Iterators over loops for transforms. Use a loop when the body is a side effect or an `.await`.
- `match`, `if let` and `let ... else` over if/else ladders. An enum over a boolean or string for
  anything with more than two states. Make invalid states unrepresentable instead of validating later.
- No shared mutable state: no `static mut`, no `Arc<Mutex<_>>`, no interior mutability.

## Errors

- An expected failure (network, auth, validation, missing file) returns `Result`. Propagate with `?`
  and add `.context("what was being attempted")` at the point where that context is known.
- The library returns `Result<T, occtoo::Error>`: one enum, one variant per kind of failure a caller
  can act on. No `anyhow` in the library. Add a variant only when a caller needs to tell it apart.
- The CLI uses `anyhow::Result`, and matches on `occtoo::Error` where it reacts to a specific kind.
- No `unwrap`, `expect`, `panic!` or indexing that can panic outside tests. `Option` for absence,
  never a sentinel value.
- Never discard an error. A best-effort step (for example a cache write) says so in a comment.
- No `unsafe`.

## CLI behaviour

- Data goes to stdout, everything for humans (prompts, spinners, progress, errors) to stderr, so
  output pipes cleanly.
- Every command works without a terminal. Never prompt when stdin is not a TTY: fail with a message
  that names the flag or environment variable to set.
- A command that writes (create, edit) takes its input two ways and no others: prompts in a
  terminal, or a JSON document through `--file` or piped stdin. The JSON has the API's field names
  and is rejected on an unknown field, so scripts and agents fail loudly on a typo.
- A command that reads prints for people by default and takes `--output json` for machines. The
  JSON keeps the API's field names; changing it is a breaking change.
- An interactive picker or prompt is only a shortcut: everything it does is reachable with
  arguments, `--output` and JSON input.
- Flags are `--kebab-case`. Environment variables are `OCCTOO_*`.
- Error messages say what failed and what to do next, and include the trace id of the failed request.

## Secrets

- Secrets are never command-line flags (they leak into shell history and process lists). They come
  from environment variables, stdin or the OS keychain.
- Never print or log a secret or token. A type that holds one does not derive `Debug`.
- No secrets in code, tests or fixtures.

## Occtoo API

- Base URL `https://api.occtoo.com`. OpenAPI contracts: `/openapi/{configuration,events,ingest,assets,media}.json`.
- A request carries either `x-api-key: <key>` or `Authorization: Bearer <token>`. Tokens come from
  `https://auth.occtoo.com` (OAuth 2.0: device flow for people, client credentials for applications).
- Every request sends `User-Agent: occtoo-cli/<version> (<os>; <arch>)` and a W3C `traceparent` header.

## Comments and formatting

- `rustfmt` defaults decide formatting. Do not hand-format around it.
- A `///` doc comment on a public item says what it does. In the library this is enforced
  (`missing_docs`). No comments that narrate the code or explain why a change was made; that goes
  in the commit body.

## Tests

- A bug is reproduced by a failing test before the fix. If a test is not practical, reproduce it
  another way, say how, and say that no test covers it.
- Pure logic: unit tests in the same file (`#[cfg(test)] mod tests`).
- Behaviour that crosses a boundary: a test in the crate's `tests/` against a local mock server. The
  library is tested through its public API, the CLI by running the binary (arguments, exit codes,
  output). One of those beats several unit tests.
- Do not write obvious tests for the sake of having tests.
- Name tests `function_scenario_outcome`, one case per test.

## Done means

`cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass. If you could not run
them, say so plainly.

## Git and pull requests

- Conventional Commits with an area scope, for commits and PR titles: `feat(auth): ...`. Only the
  standard types (`feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `build`, `ci`, `chore`, `style`),
  because versions and release notes are computed from them. `!` marks a breaking change. Renaming or
  removing a command, flag, environment variable or JSON output field is a breaking change.
- Branches: `feat/<short-slug>`. `main` is protected; changes land through pull requests.
- PR descriptions cover the net change against `main`, never the branch history: what changed and
  why, what existing users will notice, and how to test (the commands to run, with expected output).
- No AI or tool attribution lines in commits or pull requests.
