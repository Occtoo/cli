# Security policy

## Reporting a vulnerability

Email **ihor.korotenko@occtoo.com**. Do not open a public issue or pull request for a security
problem.

Include the CLI version (`occtoo --version`), your operating system, and the steps to reproduce.
Remove tokens, API keys and client secrets from anything you send.

You will get a reply that confirms the report. Please give us time to release a fix before you
disclose the problem publicly.

## Supported versions

Only the latest release receives security fixes.

## How the CLI handles credentials

- Secrets are never accepted as command-line flags. They come from environment variables or from a
  browser sign-in.
- The session of a signed-in user is stored in the operating system keychain, never in a plain file.
- Tokens and keys are never printed or logged.
