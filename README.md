# Occtoo CLI

Official command-line interface for [Occtoo](https://occtoo.com).

## Build from source

```bash
cargo install --path crates/occtoo-cli
```

The repository is a Cargo workspace: `crates/occtoo` is the Rust client library for the Occtoo API,
and `crates/occtoo-cli` is the `occtoo` binary built on it. The library is not published yet.

## Authentication

The CLI uses the first of these that is set:

| Method | How |
| --- | --- |
| Application | `OCCTOO_CLIENT_ID` and `OCCTOO_CLIENT_SECRET` environment variables |
| API key | `OCCTOO_API_KEY` environment variable |
| Your own account | `occtoo auth login`, which opens a browser to confirm a code |

Secrets are never passed as command-line flags. A browser sign-in is stored in the operating system
keychain.

```bash
occtoo auth login     # sign in through the browser
occtoo auth status    # show which credentials are in use and check them against the API
occtoo auth logout    # remove the stored session
```

## Shell completion

```bash
occtoo completions zsh > ~/.zfunc/_occtoo    # also: bash, fish, powershell, elvish
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).
