---
name: legible
description: Use when analyzing COBOL program structure, reachability, calls, copybooks, or simple dataflow with the Legible deterministic extractor.
argument-hint: "[COBOL file or structural question]"
triggers:
  - user
  - model
---

# Use Legible for COBOL ground truth

Use this skill when the user asks about COBOL structure: what runs, what calls what, copybook resolution, reachability, external calls, or simple data movement.

Legible is a deterministic extractor. Prefer its output over manually inferring structure from raw fixed-format COBOL. Do not treat its output as a complete compiler semantics proof.

## Query discipline

Do not read the full `.legible` artifact unless the task genuinely requires whole-program detail. Start small, then query exact slices. Batch every query you already know you need into ONE invocation with repeated `--select`, and add `--evidence`.

Use the release binary when available:

```sh
target/release/legible PROGRAM.CBL --copy-path COPYBOOK_DIR --evidence --select summary
```

If the binary is not built, use `cargo run -q --` from the repository root or `cargo build --release` first.

Useful selectors:

```sh
--select summary              # compact program overview: copies, diagnostics, procedures, calls, stats
--select procedures           # procedure/section table with reachability
--select proc:NAME            # one procedure neighborhood: incoming/outgoing edges, calls, flows
--select callers:NAME         # static edges that can reach NAME
--select callees:NAME         # static edges leaving NAME
--select flow:SYMBOL          # simple flows reading/writing SYMBOL
--select copies               # every COPY event and resolution status
--select diagnostics          # explicit warnings/unknowns
--select calls                # external calls
--select full                 # full structural artifact; use sparingly
```

Add `--format jsonl` when programmatically consuming output. Text format is usually best for direct agent reading. For small programs (roughly under 500 lines) that you can read in one go, reading the source directly is cheaper than querying.

Use `--encoding ENC` when input encoding is known. `auto` handles UTF-8, EUC-JP, Shift-JIS, and obvious EBCDIC CP037; explicit EBCDIC choices are `cp037`, `cp1047`, `cp500`, `cp930`, and `cp939`. Fixed-format EBCDIC columns remain byte columns before transcoding, and CP930/CP939 host DBCS spans are explicit U+FFFD unknowns.

## Corpus indexes

For cross-program questions, build or use a corpus index:

```sh
target/release/legible --index COBOL_TREE --out-dir INDEX_DIR --copy-path COPYBOOK_DIR --jobs 8
target/release/legible --index-dir INDEX_DIR --index-query closure:PROGRAM --index-query impact:COPYBOOK
```

Useful index queries: `summary`, `impact:COPYBOOK`, `closure:PROGRAM`, `callers:TARGET`, `dynamic-calls[:VAR]`, and `uncalled[:PREFIX]`. Repeat `--index-query` in one invocation. `closure` reports in-corpus static reachability, external targets, and dynamic boundaries; `impact` reports direct and nested copybook inclusion. Add `--format jsonl` for programmatic consumption.

## Interpretation rules

- `file id=N` interns paths. Record fields use those ids.
- `reach=entry` means reachable by conservative entry fallthrough.
- `reach=performed` means reachable through PERFORM/GO TO rather than initial entry fallthrough.
- `reach=entry+performed` means both modes apply.
- `reach=none` means no conservative static path was found; it does not prove runtime deadness under every dynamic condition.
- `resolution=unresolved` is an explicit unknown. Never invent the target.
- `target=variable:<name>` is a dynamic CALL target. Never treat it as a literal program.
- `copy status=unresolved` means the copybook was not present as a file. Do not hallucinate its contents.
- `copy status=resolved-template` means a build template was expanded but configure-time substitutions remain unknown.
- `flow` records are simple deterministic MOVE/INITIALIZE/READ/WRITE/REWRITE facts, not full COBOL dataflow semantics.

## Source inspection pattern

When a record carries `text=`, treat the mechanically extracted fact as confirmed by that source line; do not re-open the raw source just to re-check it. Open raw source only for facts Legible does not extract. Otherwise, use Legible line references to inspect only narrow source ranges. For example, if a procedure or edge points at line 658, read around that line rather than the whole file.

When answering, distinguish:

1. mechanically extracted facts
2. explicit unknowns
3. your own inference from source or build files

Never convert an explicit unknown into a fact unless you inspect external evidence such as generated artifacts, Makefiles, configuration, or runtime inputs — and then cite that evidence separately.
