# Legible

Legible is a deterministic Rust CLI that turns legacy COBOL into compact structural output for AI agents: copybook expansion, procedure inventory, conservative reachability, external calls, and simple data-flow edges.

The output is machine food first. It is line-oriented, stable, explicit about unknowns, and small enough for agents to consume without re-tokenizing raw fixed-format COBOL.

## Status

v0 research prototype. It parses all 1,730 ORCA production `.CBL` files without a hard error, but it is not a complete COBOL compiler front end. See `FINDINGS.md` for the empirical boundary between deterministic extraction and agent/build-system knowledge.

## Build

```sh
cargo build --release
```

On this macOS checkout, use the environment documented in `AGENTS.md`.

## Usage

Single file:

```sh
target/release/legible PROGRAM.CBL \
  --copy-path path/to/copybooks \
  --format text \
  --out PROGRAM.legible
```

JSON Lines:

```sh
target/release/legible PROGRAM.CBL \
  --copy-path path/to/copybooks \
  --format jsonl \
  --out PROGRAM.jsonl
```

Batch:

```sh
target/release/legible \
  --batch path/to/cobol-tree \
  --out-dir /tmp/legible-out \
  --copy-path path/to/copybooks \
  --jobs 8
```

Options:

- `--source-format auto|fixed|free` — defaults to `auto`
- `--format text|jsonl` — defaults to `text`
- `LEGIBLE_PROFILE=1` — prints timing breakdowns to stderr

## Text output model

Records are whitespace-separated key/value pairs. Values needing quoting use a compact quoted form; file paths are interned in `file` records.

- `meta` — program identity, source format, line/byte counts, reachability mode
- `file` — interned source/copybook path table
- `copy` — COPY event, resolution status, resolved file id, nesting depth
- `data` — level, qualified parent, PIC when extracted
- `proc` — section/paragraph inventory with reachability mode
- `edge` — static fallthrough, PERFORM, PERFORM THRU, and GO TO edges with resolution status
- `call` — external CALL target; dynamic targets are explicit as `variable:<name>`
- `flow` — simple deterministic MOVE/INITIALIZE/READ/WRITE/REWRITE data movement
- `diag` — warning or uncertainty record; unknowns are represented rather than guessed
- `stats` — aggregate counts for quick agent-side triage

JSONL emits the same record families as one JSON object per line.

## Verification

```sh
cargo fmt -- --check
cargo test
cargo build --release
target/release/legible corpora/orca/cobol/orca00/ORCGM01.CBL \
  --copy-path corpora/orca/cobol/copy \
  --out /tmp/orcgm01.legible
```
