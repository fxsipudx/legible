# Legible

Legible is a deterministic Rust CLI that extracts structure from legacy COBOL: copybook expansion, procedure inventory, conservative reachability, external calls, and simple data-flow edges. The output is line-oriented, stable, and explicit about unknowns.

## What it is good for

Measured with coding agents on the ORCA codebase (1,730 production programs), across six experiments and two models:

- **It saves tokens and time on large programs.** Agents given Legible output used roughly 35-55% fewer cumulative input tokens and finished in about half to two-thirds of the time, compared with exploring the raw source.
- **It does not make agents more correct.** Agents answered the structural questions correctly with or without it, including a cheaper model.
- **It does not help on small programs.** For a file an agent can read in one go, querying costs more than it saves.
- **How the structure is delivered matters little.** A searchable full artifact, selective queries, and a corpus-wide index all performed about the same.

The saving in non-cached input tokens is smaller (about 15-30%), so the effect on a bill is less than the headline token figures. `FINDINGS.md` has the full results, including the experiments that failed their preregistered rule.

## Status

Research prototype. It parses all 1,730 ORCA `.CBL` files without a hard error, but it is not a complete COBOL compiler front end, and it has been evaluated on one codebase. Build-generated copybooks, dynamic CALL targets and runtime behaviour are reported as unknown rather than guessed.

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

Corpus index and transitive queries:

```sh
target/release/legible \
  --index path/to/cobol-tree \
  --out-dir /tmp/legible-index \
  --copy-path path/to/copybooks \
  --jobs 8

target/release/legible \
  --index-dir /tmp/legible-index \
  --index-query summary \
  --index-query impact:COPYBOOK.INC \
  --index-query closure:PROGRAM \
  --index-query callers:TARGET \
  --index-query dynamic-calls:VARIABLE \
  --index-query uncalled:PREFIX
```

`--index` writes `programs.jsonl`, `calls.jsonl`, `copies.jsonl`,
`procedures.jsonl`, `edges.jsonl`, `flows.jsonl`, `diagnostics.jsonl`, and an
`INDEX_GUIDE.md` describing the schema. `--index-query` may be repeated and
supports `summary`, `impact:COPYBOOK`, `closure:PROGRAM`, `callers:TARGET`,
`dynamic-calls[:VAR]`, and `uncalled[:PREFIX]`; use `--format jsonl` for
machine-readable query output.

Options:

- `--source-format auto|fixed|free` — defaults to `auto`
- `--encoding ENC` — input encoding; defaults to `auto`. Supported values: `utf8`, `eucjp`, `shiftjis`/`sjis`/`cp932`, EBCDIC `cp037`, `cp1047`, `cp500`, `cp930`, and `cp939`. Auto-detects UTF-8, EUC-JP, Shift-JIS, and obvious EBCDIC CP037. CP930/CP939 host DBCS spans are replaced explicitly with U+FFFD and reported as `ebcdic-dbcs-unmapped`.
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

## Benchmarks

`bench/` contains the harness and task sets behind the numbers above: isolated fixtures, a Devin CLI runner, deterministic grading, token accounting, and oracle audits that check expected answers against raw source without using Legible.

- `benchmark.json`, `benchmark_v2.json` — preregistered raw vs full artifact vs selective queries (`PREREGISTRATION.md`, `PREREGISTRATION_V2.md`)
- `xprog_questions.json`, `run_xprog.py`, `build_xprog_index.py` — exploratory corpus-wide index spike
- `benchmark_v3_fresh.json`, `benchmark_v3_fresh_weak.json` — exploratory checks on programs unused in earlier screens
- `results/` — sanitized per-run aggregates

```sh
python3 -m unittest bench/test_benchmark.py bench/test_xprog.py -v
python3 bench/audit_v2_oracle.py
python3 bench/audit_xprog_oracle.py
```

See `bench/README.md` for how to run them.

## Verification

```sh
cargo fmt -- --check
cargo test
cargo build --release
python3 -m unittest bench/test_benchmark.py bench/test_xprog.py -v
target/release/legible corpora/orca/cobol/orca00/ORCGM01.CBL \
  --copy-path corpora/orca/cobol/copy \
  --out /tmp/orcgm01.legible
scripts/orca_context_probe.sh
```

## License

Legible is available under either the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0 (`LICENSE-APACHE`), at your option.
