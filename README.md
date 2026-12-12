# Legible

Legible is a Rust CLI for COBOL analysis, executable reference generation and differential testing. Our goal is to **deliver maintainable Java faster and at lower cost than AI working alone**, without changing business behavior.

The proposed workflow uses the compiler for supported logic and record handling, AI for design and difficult rewrites, and independent execution to check the result. Stage-0 is an internal simulator, not the Java we want a team to maintain. See the [vision](VISION.md) and [implementation plan](PLAN.md).

## Available today

1. **Deterministic structural extraction & sub-second corpus indexing:** copybook expansion (`COPY` and `EXEC SQL INCLUDE`), procedure inventory, conservative reachability, external calls, `EXEC CICS`/`EXEC SQL` boundaries, and transitive `impact:`/`closure:` queries.
2. **Stage-0 generation and differential testing (`legible translate` / `legible verify-java`):** computes byte layouts (`COMP-3`, `COMP`, zoned overpunch, `OCCURS ... DEPENDING ON`, `REDEFINES`), generates executable Java and compares a candidate with Stage-0 on seeded cases. A pass shows agreement on those observations, not equivalence to the original runtime.

## What the benchmarks show

1. **COBOL-to-Java translation without external `cobc` harness (AWS CardDemo CICS/VSAM, `swe-2-1-medium`):**
   - **Agreement with Stage-0:** All six raw translations compiled, but none matched Stage-0 on all 2,000 held-out inputs (**8.5%** mean pass rate). Differences included `FILLER` padding, `COMP-3`/`REDEFINES` layout and group `MOVE`. With Stage-0 and `verify-java`, **6/6** standalone candidates matched on all tested inputs.
   - **Speed & tokens:** Agents finished **4.58x faster** (`204 s` vs `935 s`), used **3.39x fewer output tokens** (`10.3k` vs `35.1k`), **28.9% fewer non-cached input tokens**, and **21.5% fewer cumulative input tokens**.
2. **External-compiler (`GnuCOBOL cobc 3.2.0`) frozen-holdout benchmark (`swe-2-1-high`, both conditions given 5 real `cobc` smoke I/O cases):**
   - Stage-0 Java matched native `cobc` **2,800/2,800 (100%)** across 14 core-banking rule modules before compiler freeze (`a8ed015`). On 3 untouched modules (`COMP-FARES`, `DATEUTIL`, `OFACSCRN`) judged on 200 held-out `cobc` inputs, `legible` finished **6/6 at 200/200 (100%)** (including `2/2` on `OFACSCRN`, where frozen Stage-0 scored `0/200` and the agent fixed the gap via `cobc` smoke tests), while `raw` + 5 `cobc` smoke cases finished **5/6 at 200/200** with **1 timeout at 1,800 s** (`938 s` vs `1,115 s` mean wall time incl. timeout; `-7.6%` non-cached input tokens, though `+37%` higher cached cumulative tokens on 31-513 line files).
3. **Read-only structural Q&A (ORCA, 1,730 programs):**
   - Saves **35-55%** cumulative input tokens (**15-30%** non-cached) and **~35-50%** wall time on large programs, while read-only Q&A accuracy is already at ~100% ceiling without it and small files (<500 lines) do not benefit.

The [findings](FINDINGS.md) include two important limits: the simulator falsely flagged a correct `AMLRULES` decision, and a `PAYLIMIT` regression escaped the tested workloads. These experiments do not yet establish lower cost per independently accepted migration.

## Status

Validated across **1,805 programs** in three codebases: **ORCA** (1,730 programs: `0.99 s` batch parse, `1.36 s` index, `6.15 s` batch Java translation), **AWS CardDemo** (44 CICS/batch/VSAM/Db2/MQ programs: `45.6 ms` batch Java translation, `44/44` `verify-java` pass), and **IBM CICS GenApp** (31 CICS+Db2 programs: `23.4 ms` batch Java translation, `31/31` `verify-java` pass). Build-generated or absent third-party copybooks, dynamic `CALL` targets, and external SQL/CICS execution are surfaced explicitly as unknowns/mockable host boundaries rather than guessed.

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

## Stage-0 Java translation and differential testing

Legible can also mechanically translate a COBOL program into a small,
self-contained Java project. The generated `Stage0Program.java` preserves exact
byte-array data layout (`DISPLAY`, overpunched signs, `COMP-3`, binary COMP,
`OCCURS`, and `REDEFINES`) and uses a pc-dispatch state machine so very large
programs stay within JVM method-size limits. `CandidateProgram.java` starts as
a delegating template to replace with idiomatic Java; `EquivalenceHarness.java`
seed-fuzzes linkage inputs and compares final linkage bytes, return code, and
all host-side traces bit-for-bit. See `VISION.md` for the design.

Translate one program:

```sh
target/release/legible translate PROGRAM.CBL \
  --to java \
  --out-dir out/program-java \
  --copy-path path/to/copybooks \
  --source-format fixed
```

Translate one program in **black-box verifier mode** (`--black-box` precompiles `Stage0Program` + `EquivalenceHarness` into `oracle.jar`, emits a compact `layout.txt` byte-offset table, and hides `Stage0Program.java` / `manifest.json` so AI agents write clean-room Java from COBOL source alone):

```sh
target/release/legible translate PROGRAM.CBL \
  --to java \
  --black-box \
  --out-dir out/program-blackbox \
  --copy-path path/to/copybooks
```

Translate a corpus in parallel:

```sh
target/release/legible translate \
  --batch path/to/cobol-tree \
  --to java \
  --out-dir out/corpus-java \
  --copy-path path/to/copybooks \
  --jobs 8
```

Compile and verify a generated project with seeded equivalence fuzzing:

```sh
target/release/legible verify-java \
  --dir out/program-java \
  --runs 2000 \
  --seed 1 \
  --standalone-candidate
```

`--standalone-candidate` rejects a candidate that textually delegates to
`Stage0Program`. On a mismatch the harness exits non-zero and prints the run,
seed, initial linkage hex, and the first linkage/trace/exception difference.

A module's isolated pass does not imply it behaves correctly inside the batch
system that calls it (see FINDINGS.md, "Compositional cage check"). Upstream
contracts make the cage check the module under the inputs and run-unit
behaviour it actually sees. They are off by default and also apply to
`--black-box` projects, whose harness ships in `oracle.jar`:

- `--recorded FILE` — base inputs on linkage blocks recorded at the module boundary in a real run, one per line as `LGREC:<hex>|` (a tracing build's `DISPLAY FUNCTION HEX-OF(...)`) or bare hex, recombined field- and occurrence-wise
- `--domain FILE` — redraw field groups from reference data: `OFF:LEN[,OFF:LEN...]<TAB>value|value...[<TAB>invalid|...]`
- `--boundary` — put a numeric input on a comparison operand the oracle evaluates, exactly or one unit either side
- `--search` — branch-distance search toward one comparison the oracle reaches, for limits that depend on several inputs
- `--callee DIR` — run `CALL 'X'` against the `legible translate` output of X in DIR instead of the mock (repeatable)
- `--sequence K` — make K successive calls per run against one run unit per side, so `WORKING-STORAGE`, host and callee state and Java instance state carry over between calls
- `--linkage NAME` — the `USING` parameter the contracts write (default: the first)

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
