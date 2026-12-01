# Contributing

Thanks for helping improve the Occtoo CLI.

## Before you start

- For a bug, open an issue with the command you ran, what you expected, what happened, and the
  trace id from the error message if there is one. Remove tokens and keys from anything you paste.
- For a new command or a behaviour change, open an issue first so the shape can be agreed before
  you write code.
- Security problems do not go in issues. See [SECURITY.md](SECURITY.md).

## Setup

Install the stable Rust toolchain with [rustup](https://rustup.rs), then:

```bash
cargo run -- --help
```

## Making a change

The coding rules live in [AGENTS.md](AGENTS.md). They apply to people and coding agents alike; read
them before your first change. In short: smallest change that works, pure functions with effects at
the edge, expected failures as `Result`, no secrets on the command line.

Before you open a pull request, all three must pass:

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

## Pull requests

- Branch from `main` as `feat/<short-slug>`.
- Title in Conventional Commits form with an area scope, for example `feat(auth): add logout`.
- Describe what changed and why, what existing users will notice, and how to test it.
- Keep one change per pull request.

## Releases

1. Create a GitHub release on `main` with a new tag `v<version>`, for example `v0.2.0`, and let
   GitHub generate the notes. Pick the version from the commits since the last release: `fix` is
   a patch, `feat` a minor version, and `!` a major one.
2. Publishing the release starts the Release workflow, which builds the CLI for macOS, Linux and
   Windows with the version from the tag and attaches the archives. Until they are attached, a
   few minutes, the install script fails, because the newest release has no files yet.

The version in `Cargo.toml` is not changed for a release; builds from source show it as it is.

By contributing you agree that your work is released under the [MIT License](LICENSE).
