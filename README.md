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
occtoo whoami         # user, organization and roles, read from the access token
```

## Sources

```bash
occtoo sources list                     # in a terminal: type to filter, Enter shows the source
occtoo sources list --name chair --type media --output json
occtoo sources show products            # the source and its properties; long lists are searchable
occtoo sources create                   # answer prompts
occtoo sources edit products            # answer prompts, current values filled in
```

Create and edit also take JSON, from a file or stdin, so scripts and agents can drive them:

```bash
echo '{"id": "products", "name": "Products", "type": "Generic"}' | occtoo sources create --output json
occtoo sources edit products --file changes.json
```

A new source can carry its properties, in the prompts or in the JSON:

```json
{
  "id": "products",
  "name": "Products",
  "properties": [
    { "id": "sku", "displayName": "SKU", "type": "Text" },
    { "id": "tags", "type": "List", "delimiter": "," }
  ]
}
```

## Events

Watch events live. The stream reconnects by itself and continues after the last event it showed.

```bash
occtoo events subscribe
occtoo events subscribe --filter 'type eq "source.updated" and sourceId eq "products"'
occtoo events subscribe --output json | jq .data     # one JSON document per line
```

## Shell completion

```bash
occtoo completions zsh > ~/.zfunc/_occtoo    # also: bash, fish, powershell, elvish
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).
