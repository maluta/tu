# Contributing

Thanks for contributing to `tu`.

## Scope

`tu` is intentionally narrow:

- deterministic token estimation for files and directories
- explicit model/media assumptions
- predictable CLI and JSON output

Changes that add hidden heuristics, OCR, or broad ingestion-platform behavior are unlikely to be accepted unless they preserve that scope.

## Local workflow

Use the stable Rust toolchain and run:

```bash
cargo fmt --check
cargo test
```

Gemini integration-style tests are ignored by default because they require local TCP sockets for `mockito`. Run them explicitly when your environment supports that:

```bash
cargo test -- --ignored
```

If you touch media handling, also test the CLI manually against a representative file.

## Pull requests

Please keep PRs focused.

- explain the user-visible change
- add or update tests when behavior changes
- update `README.md` when CLI flags, output, or caveats change
- call out tradeoffs or follow-up work explicitly

## Review expectations

PRs are reviewed for:

- correctness and regression risk
- clarity of CLI/documentation behavior
- fit with the project scope
- test coverage for non-trivial logic

## Reporting bugs

Use the GitHub issue templates when possible. For security-sensitive reports, follow [SECURITY.md](SECURITY.md) instead of opening a public issue.
