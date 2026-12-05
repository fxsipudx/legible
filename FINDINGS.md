# Legible findings: where deterministic COBOL extraction ends

Corpus: ORCA production COBOL mirror under `corpora/orca` (not committed). Validation run covered 1,730 `.CBL` files with copybooks supplied from `corpora/orca/cobol/copy`.

## Current validation result

- 1,730 / 1,730 files completed with batch status `ok`; zero hard parse/read errors.
- Release binary batch wall time: 3.14 seconds on an 8-core Apple M2 (`--jobs 8`), including writing about 373 MB of structural text output.
- Aggregate per-file analysis time was about 21.7 CPU-seconds across workers; mean per file 12.6 ms, dominated by a small number of multi-megabyte programs.
- `ORCGM01.CBL` (1,727 lines): about 7.3 ms warm end-to-end.
- `ORCR0640.CBL` (about 2.0 MB): about 50-54 ms warm end-to-end.
- ORCA smoke output for `ORCGM01.CBL`: 69 procedures, 67 reachable, 16 external calls, 1,282 data items, 331 simple flow records, 38 COPY events, 4 warnings.
- `--format jsonl` output for `ORCGM01.CBL` validates as JSON Lines with `jq`.
- Re-running the same input produces byte-identical structural output; timing is reported on stderr/batch logs rather than embedded in the output format.
- Independent fixed-format audit of `ORCGM01.CBL` found exact agreement on all 69 section/paragraph headers, all 9 GO TO source lines, and all 16 CALL source lines. The 51 extracted PERFORM references also matched the source after excluding inline `PERFORM VARYING` and `END-PERFORM` lines, which are not procedure references.
- The two `ORCGM01.CBL` procedures marked unreachable are the section `4201-GYOUMU92-SYORI-SEC` and its exit paragraph; the only external PERFORM of that section is commented out at source line 977.
- Unit/integration tests cover COPY expansion, unresolved copybooks, commented-out PERFORM exclusion, duplicate/qualified paragraph resolution, unreachable sections, selective query shape, deterministic emission independent of elapsed time, JSONL shape, and EUC-JP literal decoding.

These are smoke and targeted structural audits, not proof of compiler-equivalent semantics.

## v1 update: selective agent context

v1 adds `--select`, compact query-specific file tables, an agent usage skill at `.devin/skills/legible/SKILL.md`, deterministic `legible/1` output, and correct legacy decoding for ORCA's Japanese literals.

The important context measurement is not just “parser output exists.” The full artifact is *larger* than the raw source, so dumping the full artifact into an agent cannot be the product win. The win is selective retrieval. `scripts/orca_context_probe.sh` reproduces this ORCGM01 measurement:

| input | bytes | lines |
|---|---:|---:|
| raw source | 67,886 | 1,727 |
| full Legible artifact | 159,138 | 1,907 |
| `summary` | 10,594 | 96 |
| `procedures` | 9,157 | 73 |
| `proc:910-DBSELECT-SEC` | 1,147 | 11 |
| `callers:910-DBSELECT-SEC` | 775 | 7 |
| `flow:MCP-FUNC` | 970 | 11 |
| `diagnostics` | 1,308 | 11 |

Bytes are a proxy for context cost, not a direct tokenizer measurement. On this fixture, the query slices are roughly 6.4x smaller than source for `summary`, 59x smaller for the DBSELECT procedure neighborhood, and 88x smaller for its caller slice. Each query still reparses and analyzes the file, taking about 8-10 ms warm for ORCGM01.

The same script checks deterministic objective probes: procedure/reachability counts, copybook counts, the DBSELECT PERFORM edge, the ORCDBMAIN external call, the caller edge, the six MCP-FUNC flows, and the explicit unresolved `MCPAREA` diagnostic. All probes pass.

This is evidence for the context-size design hypothesis, not yet a controlled agent-quality ablation. A raw-vs-Legible task benchmark with independent agent runs remains necessary.

## v1 agent benchmark: Devin SWE-2.1 Medium screen

The preregistered 18-run small-sample screen was executed on 2026-12-05 with Devin CLI `3000.16.16`, exact requested model `swe-2-1-medium`, sandboxed isolated workspaces, disabled subagents, disabled documented external config importers, restricted network/web access, and ATIF transcript export. All 18 runs wrote parseable answers; all served-model annotations were SWE-2.1 Medium/`swe-2-1-medium`. Automated transcript audit found zero web-tool calls, zero network shell commands, zero references to denied repository/benchmark roots, and zero parent-directory traversal attempts. Sanitized aggregates are committed at `bench/results/2026-12-05-devin-swe-2-1-medium/`; verbose ATIF transcripts remain local because they contain harness-local absolute paths and large system/tool context.

Token figures are cumulative prompt/input tokens across all model steps, including cached prompt tokens. They are not unique bytes read. Devin's fixed harness context is substantial — roughly 12.5k prompt tokens before the first action — so fixed overhead dominates small tasks.

| condition | mean accuracy | mean input tokens | input-token ratio vs raw |
|---|---:|---:|---:|
| raw | 0.990196 | 149,793 | 1.000 |
| full | 1.000000 | 130,624 | 0.872 |
| select | 1.000000 | 115,855 | 0.773 |

The preregistered decision rule did **not** pass:

- select-minus-raw accuracy gain: `+0.009804`, far below the required `+0.10`
- select/raw input-token ratio: `0.773`, missing the required `<=0.70`
- select-minus-full accuracy delta: `0.0`
- select/full input-token ratio: `0.887`, far above the required `<=0.50`

Therefore the registered result is **not strong support for selective retrieval** and **not evidence that select is preferable to full artifacts** under the strict screen. This negative/inconclusive result matters: the byte-size probe alone would have overstated the current product proof.

The per-program pattern is more informative:

| program | raw mean tokens | full mean tokens | select mean tokens | select/raw | select/full |
|---|---:|---:|---:|---:|---:|
| ORCBUPMAIN, small/easy | 64,132 | 56,343 | 69,492 | 1.084 | 1.233 |
| ORCGM01, large/nasty | 235,454 | 204,905 | 162,218 | 0.689 | 0.792 |

Interpretation:

1. On the large nasty program, selective retrieval had the lowest mean input tokens: about **31.1% fewer than raw** and **20.8% fewer than full**, with perfect accuracy in all three replicates.
2. On the small easy program, selective retrieval was counterproductive: agents could answer directly from source, and the skill/tool overhead cost more than it saved.
3. Accuracy was near ceiling overall. The only scored error was in raw `ORCGM01` replicate 3: the agent found the commented-out evidence line but still misclassified the section as `entry` rather than `none`. Full and select answered that trap correctly in every replicate.
4. Agents rationally did not always use available structure. In select, Legible was used in 3/3 large-program runs but only 1/3 small-program runs. In full, the artifact was opened in 3/3 large-program runs and 2/3 small-program runs.
5. Wall time is not meaningful as a performance endpoint here: `ORCBUPMAIN` select replicate 2 took 2,027 seconds despite normal token usage because adjacent transcript steps have an approximately 31-minute timestamp gap; this looks like harness/model-service latency rather than task work.

The main product lesson is narrower but real: Legible's current value appears when the program is large enough that mechanical structure retrieval replaces agent search and rereading. It does not help when the whole program is trivially inspectable. The next experiment should use harder tasks/programs that avoid the accuracy ceiling, more replicates, and skill/prompt variants that measure whether agents can trust correct deterministic slices without unnecessary raw-source verification.

## What pure determinism already covers

The deterministic layer is useful at production scale for:

1. Fixed-format normalization: sequence area, indicator column, comment exclusion, line continuation, and fixed/free detection.
2. COPY discovery and nested expansion when copybooks exist as files.
3. Case-insensitive copybook resolution across conventional copy directories.
4. COPY REPLACING for simple pseudo-text substitution forms currently encountered.
5. Procedure/section inventory in real fixed-format code.
6. Static PERFORM, PERFORM THRU, GO TO, and fallthrough edge extraction.
7. Conservative reachability distinguishing entry fallthrough from PERFORM-only reachability.
8. Qualified duplicate paragraph references such as `PERFORM x IN section`.
9. Detection of commented-out PERFORMs, avoiding false reachability.
10. Static external CALL extraction, with dynamic CALLs explicitly marked `variable:<name>`.
11. Simple dataflow extraction for MOVE, INITIALIZE, READ, WRITE, and REWRITE.
12. Stable diagnostics for uncertainty instead of invented structure.
13. Selective retrieval of small structural slices rather than requiring agents to ingest whole programs or whole artifacts.
14. Byte-preserving fixed-format decoding for UTF-8, EUC-JP, and Shift-JIS inputs within the documented detection limits.

## The empirical boundary

ORCA confirms that the hard boundary is not ordinary parsing speed. It is missing environment knowledge.

### 1. Build-generated copybooks are not files in the source tree

There were 1,658 `unresolved-copy` diagnostic occurrences, and every one was `MCPAREA`.

This is not a parser miss. ORCA generates `MCPAREA` at build time:

```make
MCPAREA: $(top_builddir)/lddef/directory
	copygen -mcp -dir $(top_builddir)/lddef/directory -record $(top_builddir)/record -ddir $(top_builddir)/lddef > $@
```

No static file exists for Legible to read. The correct deterministic behavior is exactly what v0 does: emit `unresolved-copy` and continue. Fabricating the copybook would be worse than marking it unknown.

### 2. Autoconf templates are visible but semantically incomplete

There were 68 `template-copybook` diagnostic occurrences:

- 59 `CPCOMMONSHELL.INC`
- 6 `CPHOMEDIR.INC`
- 2 `CPCOMMONSHELLMST.INC`
- 1 `CPCOMMONSHELL1.INC`

ORCA stores these as `.INC.in` templates containing `@...@` substitutions filled in by the build. Legible can deterministically expand the template text and mark it `resolved-template`, but the substituted values depend on configure-time paths and generated length constants.

### 3. Dynamic CALL targets need values, not grammar

The ORCA batch emitted 22,074 static external calls and 88 dynamic calls. Frequent dynamic variables included `ORCSPRTNM-PRTPG`, `WRK-SEIKYU-PG`, `WRK-SYOHOU-PG`, and `WRK-MEISAI-PG`.

Some assignments may be constant-propagable in simple cases, but the general target is input-, configuration-, or control-flow-dependent. v0 correctly emits `variable:<name>` instead of guessing.

### 4. Real code uses hostile but valid names

ORCA contains duplicate procedure names and names visually confusing digits with letters, such as `31O-SPASET-EXT` and `51O-GSRAUTH-EXT`. Batch diagnostics recorded:

- 241 `duplicate-procedure-name` occurrences
- 131 `confusable-procedure-name` occurrences

This is a strong argument for deterministic extraction: these are exactly the places agents hallucinate or collapse distinct symbols. Legible preserves duplicates and uses qualification/locality where possible rather than flattening names prematurely.

### 5. Some COBOL features are control-flow hostile by design

v0 has explicit handling or diagnostics for these boundaries, but ORCA did not exercise all of them:

- `ALTER` makes GO TO targets mutable.
- `EXEC SQL` is opaque embedded-language behavior in v0.
- Procedure pointers, dynamic calls, nested/interprogram communication, and runtime input-dependent branching are not statically knowable from one file.
- Conditional execution can be represented as possible edges, not definite runtime behavior.

### 6. Dataflow is deliberately shallow

v0 extracts simple deterministic movement only. It does not yet claim full COBOL data semantics:

- no complete REDEFINES/RENAMES/OCCURS semantics
- no arithmetic-expression flow
- no STRING/UNSTRING flow
- no CALL USING alias/effect analysis
- no SQL host-variable analysis
- no cross-program data coupling beyond explicit CALL records

### 7. Encoding is deterministic now, but detection is still bounded

v0 incorrectly treated ORCA as merely “Shift-JIS-era” and decoded text as lossy UTF-8. Closer inspection showed ORCA is actually using EUC-JP byte sequences in the audited literals. For example, source line 1637 now correctly yields `マスタ更新はありませんでした。` rather than replacement characters or halfwidth mojibake.

v1 detects UTF-8, EUC-JP, and Shift-JIS deterministically using byte-pair evidence with replacement-count tie breaking, while still slicing fixed-format columns as bytes before decoding. This is a bounded solution, not universal encoding inference. EBCDIC, CP930/IBM variants, mixed encodings, and ambiguous short files still need explicit handling or user-specified encoding configuration.

## Conclusion

The v0 answer: deterministic extraction goes much farther than “just parsing.” It can provide a trustworthy structural spine over thousands of production files in seconds. The places it fails are mostly not grammar problems; they are absent build artifacts, configure-time substitutions, dynamic values, and runtime/control-flow semantics.

The right hybrid design is therefore not “LLM guesses missing structure.” It is:

1. deterministic extraction of everything mechanically knowable;
2. typed unknowns for everything else;
3. an agent or build-aware collector that resolves those unknowns from Makefiles, generated artifacts, configuration, or runtime evidence;
4. feeding those resolutions back as explicit inputs so the trust boundary remains inspectable.

## Next candidates

Completed in v1: selective `--select` queries, compact query-specific file tables, the agent usage skill, deterministic `legible/1` output, and bounded EUC-JP/Shift-JIS decoding.

Highest-value remaining work:

- Build benchmark v2 from the completed Devin screen: choose harder/larger tasks that avoid the accuracy ceiling, increase replicates enough to estimate variance, preserve transcript/security auditing, and test whether a more opinionated Legible skill can reduce redundant raw-source verification without increasing hallucination.
- Complete the target-level oracle audit for one nasty file: manually verify every extracted edge target and diagnostic in `ORCGM01.CBL`.
- Parse ORCA build metadata enough to generate or ingest `MCPAREA` provenance as explicit evidence.
- Add explicit `--encoding` configuration for cases heuristic detection cannot settle, especially EBCDIC/CP930-family input.
- Add simple deterministic constant propagation for direct `MOVE literal TO variable; CALL variable` chains.
- Improve COPY REPLACING from text substitution to token-aware pseudo-text matching.
- Model CALL USING effects and additional flow verbs.
- Add a repository-level index for cross-program static call queries.
- Run X-COBOL breadth corpus and classify failures by deterministic vs environment-dependent causes.
