# tu

`tu` is a `du`-style CLI for estimating LLM token usage for files and directories.

It is meant for prompt budgeting, repo inspection, and understanding how different file types turn into model input. Local counts are explicit about their assumptions instead of pretending tokens are universal.

## Project status

`tu` is functional and actively evolving.

- The CLI is usable for day-to-day inspection work.
- Pre-1.0 behavior may still change when model assumptions or file-handling rules need to be corrected.
- Contributions are welcome, but the project keeps a narrow scope: deterministic token estimation, not full content ingestion or OCR.

## What `tu` counts

- Plain text and text-like files with OpenAI's `o200k_base` tokenizer
- `.xlsx` files by extracting workbook text before tokenization
- `.pdf` files by extracting embedded page text before tokenization
- Images with GPT-4.1-family image token rules
- Video as a proxy estimate by sampling frames and charging each frame as an image
- Optional Gemini `countTokens` results beside the local estimate

## Why this exists

Unlike bytes on disk, tokens depend on:

- the tokenizer
- the target model
- image detail level
- how non-text assets are converted into model input

`tu` makes those assumptions visible in the CLI output and JSON output.

## Requirements

- Rust 1.85+
- `ffprobe` on `PATH` if you want video estimates
- `GEMINI_API_KEY` if you want Gemini `countTokens`

## Installation

Clone the repository, then install from source:

```bash
cargo install --path .
```

To enable Gemini counting:

```bash
export GEMINI_API_KEY=your_api_key_here
```

The repository also includes [`.env.example`](.env.example) with the optional Gemini-related environment variables.

## Usage

```bash
tu .
tu README.md
tu --summarize --human-readable .
tu --all --max-depth 2 ./src
tu --json --model gpt-4.1-mini --image-detail low .
tu --gemini --summarize sample.xlsx
tu --gemini --gemini-model gemini-2.0-flash --all media/
```

## Flags

- `-s`, `--summarize`: print only totals for each requested path
- `-a`, `--all`: include file entries when scanning directories
- `-d`, `--max-depth <N>`: limit printed depth
- `-h`, `--human-readable`: show `K`, `M`, `B` token units
- `--json`: emit structured output
- `--learn`: explain the counting assumptions in the output
- `--model <MODEL>`: one of `gpt-4.1`, `gpt-4.1-mini`, `gpt-4.1-nano`
- `--gemini`: also call Gemini `countTokens` and print a comparison column
- `--gemini-model <MODEL>`: Gemini model to query, default `gemini-2.0-flash`
- `--image-detail <DETAIL>`: `high` or `low`
- `--video-fps <FPS>`: frame sampling rate for video proxy estimates
- `--include-hidden`: include dotfiles and hidden files
- `--follow-symlinks`: follow symlink targets
- `--no-media`: skip image and video estimation
- `--verbose-skips`: print skipped files and reasons to stderr

## File handling

### Counted directly

- `.txt`, `.md`, `.csv`, `.json`, `.yaml`, source code, and other decodable text files

### Special handling

- `.xlsx`: counts extracted cell/shared-string text rather than raw ZIP bytes
- `.pdf`: counts text extracted from pages rather than raw PDF bytes
- images: estimates image input tokens for the selected GPT-4.1 family model
- video: estimates token usage by probing width, height, and duration with `ffprobe`, then sampling frames at `--video-fps`

### Skipped

- unsupported binary files
- unreadable files
- video files when `ffprobe` is unavailable

## Remote API behavior

Without `--gemini`, counts stay local.

With `--gemini`, `tu` sends content to Google's Gemini API:

- text is sent directly to `countTokens`
- images and PDFs are sent inline
- video is uploaded to the Gemini Files API, counted, then deleted on a best-effort basis

This means local counts and Gemini counts are intentionally different products with different tokenizers and media handling.

## Development

Run the default local checks:

```bash
cargo fmt --check
cargo test
```

Gemini integration-style tests use `mockito` and are ignored by default because some restricted environments do not allow opening local TCP sockets. Run them explicitly on a machine that supports that:

```bash
cargo test -- --ignored
```

If you change CLI behavior, output format, or file handling, update the README and tests in the same change.

## Known limitations

- GPT-4.1 does not currently accept native video input; video support in `tu` is a proxy estimate, not direct API billing parity.
- Image token rules and tokenizer mappings can change when model or platform behavior changes.
- Gemini counts are remote API results for the chosen Gemini model and will differ from local counts by design.
- `xlsx` counting does not render charts, inspect embedded media, or execute formulas.
- `pdf` local counts use extracted text only with no OCR, so scanned or image-only PDFs contribute little or no local text.
- Very large inline Gemini requests can fail even when the local count succeeds.
- Hidden files are excluded by default.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development workflow and review expectations.

## Security

See [SECURITY.md](SECURITY.md) for vulnerability reporting guidance.

## License

MIT. See [LICENSE](LICENSE).
