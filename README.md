# Legible

Legible is a deterministic Rust CLI that turns legacy COBOL into compact structural output for AI agents: copybook expansion, procedure inventory, conservative reachability, external calls, and simple data-flow edges.

The output is machine food first. It is line-oriented, stable, explicit about unknowns, and designed for selective retrieval: agents should query small structural slices instead of reading an entire raw COBOL file or an entire full structural artifact.

## Status

v1 research prototype. It parses all 1,730 ORCA production `.CBL` files without a hard error and now exposes selective agent-facing queries, but it is not a complete COBOL compiler front end. See `FINDINGS.md` for the empirical boundary between deterministic extraction and agent/build-system knowledge.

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

Selective agent-facing queries:

```sh
target/release/legible PROGRAM.CBL \
  --copy-path path/to/copybooks \
  --select summary
```

Repeat `--select` to batch several structural slices into one invocation. Add `--evidence` to append the decoded source line text to COPY, CALL, flow, and PERFORM/GO TO edge records:

```sh
target/release/legible PROGRAM.CBL \
  --copy-path path/to/copybooks \
  --evidence \
  --select summary \
  --select callers:MAIN-SECTION \
  --select flow:WS-FLAG
```

Supported selectors:

- `summary` — compact overview: abnormal copies, diagnostic counts, procedure table, calls, stats
- `procedures` — procedure/section table with reachability
- `proc:NAME` — matching procedure neighborhood with incoming/outgoing edges, calls, and flows
- `callers:NAME` — static edges that can reach `NAME`
- `callees:NAME` — static edges leaving `NAME`
- `flow:SYMBOL` — simple flows reading or writing `SYMBOL`
- `copies` — all COPY events and resolution statuses
- `diagnostics` — explicit warnings and unknowns
- `calls` — external calls
- `full` — the complete structural artifact; use sparingly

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
- `--select QUERY` — emit a compact structural slice instead of the full artifact; may be repeated
- `--evidence` — with `--select`, append source-line evidence to copy/call/flow and PERFORM/GO TO edge records
- `LEGIBLE_PROFILE=1` — prints timing breakdowns to stderr

## Text output model

Records are whitespace-separated key/value pairs. Values needing quoting use a compact quoted form; file paths are interned in `file` records.

- `query` — selector used for a selective result, with match count when applicable
- `meta` — program identity, source format, line/byte counts, reachability mode
- `file` — interned source/copybook path table
- `copy` — COPY event, resolution status, resolved file id, nesting depth
- `copy-summary` — aggregate COPY resolution counts
- `data` — level, qualified parent, PIC when extracted
- `proc` — section/paragraph inventory with reachability mode
- `edge` — static fallthrough, PERFORM, PERFORM THRU, and GO TO edges with resolution status
- `call` — external CALL target; dynamic targets are explicit as `variable:<name>`
- `flow` — simple deterministic MOVE/INITIALIZE/READ/WRITE/REWRITE data movement
- `diag` — warning or uncertainty record; unknowns are represented rather than guessed
- `diag-summary` — aggregate diagnostic counts by kind
- `stats` — aggregate counts for quick agent-side triage

JSONL emits the same record families as one JSON object per line.

## Agent benchmark

`bench/` contains a preregistered small-screen experiment comparing raw COBOL, full Legible artifacts, and selective Legible queries on objective ORCA structural tasks. It builds isolated fixtures, runs an Anthropic tool-use harness when `ANTHROPIC_API_KEY` is available, grades exact answers deterministically, and reports token/context usage.

```sh
python3 bench/run_benchmark.py prepare --out /tmp/legible-bench-run
python3 -m unittest bench/test_benchmark.py -v
```

See `bench/PREREGISTRATION.md` before interpreting or changing the experiment.

## Verification

```sh
cargo fmt -- --check
cargo test
cargo build --release
python3 -m unittest bench/test_benchmark.py -v
target/release/legible corpora/orca/cobol/orca00/ORCGM01.CBL \
  --copy-path corpora/orca/cobol/copy \
  --out /tmp/orcgm01.legible
scripts/orca_context_probe.sh
```
