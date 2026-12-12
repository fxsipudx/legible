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

## v2 agent benchmark: large-program Devin screen

Benchmark v2 was frozen as a separate experiment in `bench/PREREGISTRATION_V2.md` before any v2 scoring session. It used three larger ORCA programs (`ORCGKT01`, `ORCGKT02`, `ORCGS02`), 19 independently audited structural tasks, three conditions, and three replicates: 27 valid Devin CLI sessions in total. The runner, exact model, isolation, network restrictions, and audit mechanism were the same as v1: Devin CLI `3000.16.16`, requested model `swe-2-1-medium`, served model annotations SWE-2.1 Medium/`swe-2-1-medium`. Sanitized aggregates are at `bench/results/2026-12-05-devin-swe-2-1-medium-v2/`; verbose ATIF transcripts remain local.

One operational caveat is recorded in the aggregate `attempt` fields: 16 first-pass sessions were accidentally interrupted externally before completion. They were treated as infrastructure failures under the preregistration, excluded before score analysis, and rerun. The final valid set has 27/27 parseable answers, 27/27 exit-status-zero sessions, and zero automated security-audit findings for web use, network shell commands, denied-root references, or parent-directory traversal. Because retries were clustered later in time, time/service drift is a larger limitation than in v1.

### Registered result

| condition | mean accuracy | mean input tokens | input-token ratio vs raw |
|---|---:|---:|---:|
| raw | 0.990741 | 1,306,314 | 1.000 |
| full | 1.000000 | 600,942 | 0.460 |
| select | 1.000000 | 595,562 | 0.456 |

The preregistered strong-support rule still did **not** pass:

- select-minus-raw accuracy gain: `+0.009259`, below the required `+0.10`
- select/raw input-token ratio: `0.455910`, passing the required `<=0.70`
- therefore `strong_select_support=false`

The cost side is now much stronger than in v1: these were all large programs, and selective retrieval used about **54.4% fewer cumulative input tokens than raw**. But the accuracy side remained at ceiling, so v2 still does not prove an accuracy improvement.

Per-program means:

| program | raw accuracy | full accuracy | select accuracy | raw input | full input | select input | select/raw |
|---|---:|---:|---:|---:|---:|---:|---:|
| ORCGKT01 | 1.000 | 1.000 | 1.000 | 1,416,650 | 563,490 | 600,005 | 0.424 |
| ORCGKT02 | 0.972 | 1.000 | 1.000 | 1,114,392 | 634,460 | 570,888 | 0.512 |
| ORCGS02 | 1.000 | 1.000 | 1.000 | 1,387,899 | 604,875 | 615,793 | 0.444 |

### The accuracy ceiling was worse than the score suggests

There was only one imperfect scored run: `ORCGKT02/raw/rep1`, 22/24. It lost both points on `kt02_duplicate_paragraphs`. Inspection showed that the agent found the factually correct duplicate names, sections, and lines, but emitted the nested key `containing_section` instead of the oracle key `section`.

That is a benchmark design flaw, not evidence of a structural reasoning error. The prompt said “containing section” but did not explicitly state that the nested JSON key had to be exactly `section`; Legible-oriented conditions were more likely to use `section` because that is the extractor's field name. Under the frozen preregistered scoring the zero stands and must be reported, but post-hoc inspection means the tiny raw accuracy deficit should not be interpreted as evidence that raw structurally misunderstood the program. In substance, v2 still hit the accuracy ceiling.

A v3 oracle must specify nested object keys exactly and include schema-compliance probes independent of structural correctness.

### Full artifacts are already an active competitor

Select was not materially better than full:

| ratio | full/raw | select/raw | select/full |
|---|---:|---:|---:|
| cumulative input tokens | 0.460 | 0.456 | 0.991 |
| noncached input tokens | 0.541 | 0.852 | 1.574 |
| output tokens | 0.433 | 0.499 | 1.153 |
| model steps | 0.766 | 0.689 | 0.900 |
| wall seconds | 0.352 | 0.421 | 1.196 |

This confirms the v1 methodological concern: a full artifact in the workspace is not “stuff the whole artifact into context.” Agents grep/search it selectively. Consequently the full artifact already behaves like a local structural database. The current `--select` interface is validated as a way to produce focused facts, but this experiment provides **no evidence that it is superior to simply supplying the searchable full artifact** in a Devin-style harness.

The noncached-input sensitivity is especially important. Select had the lowest cumulative input tokens when cached prompt tokens were included, but its noncached input tokens were only about 15% lower than raw and were 57% higher than full. Prompt caching, repeated fixtures, and tool-output cache behavior therefore matter a lot. The input-token result is real as a registered context-burden endpoint, but it should not be read as an equally large monetary or unique-information reduction.

### Access-pattern observations

Access patterns were consistent with the assigned conditions:

- `legible_used=true` in 9/9 select runs.
- `artifact_opened=true` in 9/9 full runs.
- neither artifact nor Legible use appeared in raw runs.

Across the nine select runs, agents invoked Legible roughly ten times per run on average, using `summary`, `procedures`, `proc:*`, `callers:*`, `calls`, `copies`, `diagnostics`, and `flow:MCP-FUNC`. However, they still performed many targeted raw-source verification commands. Heuristic transcript counting suggests select/full agents used substantially fewer source-scanning commands than raw agents, but select did not eliminate redundant verification. A more opinionated Legible skill or richer extraction coverage remains worth testing, provided it does not encourage blind trust beyond Legible's documented semantics.

### v2 conclusion

The strongest supported claim is now narrower and more useful:

> On large fixed-format ORCA programs, giving a Devin-style agent access to deterministic structure — either as a grep-able full artifact or through Legible selectors — preserved perfect scored accuracy while roughly halving cumulative prompt/input tokens relative to raw-source exploration in this benchmark.

The experiment does **not** support the stronger claims that:

1. Legible improves accuracy, because raw was also at ceiling aside from the schema artifact;
2. selector-based retrieval is better than a full searchable artifact, because their accuracy and cumulative input tokens were essentially identical;
3. the input-token reduction is entirely unique information or monetary cost, because cached-token behavior dominates the cumulative-input measure.

The next benchmark should not merely make programs larger. It needs unambiguous nested schemas, tasks that distinguish factual reasoning from formatting compliance, less cache-sensitive cost measurements, and harder negative/unknown cases where raw agents are more likely to hallucinate. It should also compare “full artifact” and “selectors” as product variants rather than assuming selectors are obviously superior.

## Cross-program index spike (exploratory, not preregistered)

After two single-file screens hit the accuracy ceiling, a small spike tested whether a corpus-level structural index helps on multi-hop questions over all 1,730 ORCA programs. `bench/build_xprog_index.py` concatenates per-program artifacts into grep-friendly JSONL files (about 245 MB, mostly flow records); `bench/run_xprog.py` gives a Devin CLI agent (SWE-2.1 Medium, same isolation as before) either the raw corpus or the raw corpus plus the index. Five questions (`bench/xprog_questions.json`, 30 points) cover live-versus-dead callers, nested copybook impact, dynamic CALL candidates, never-called programs, and a transitive call closure. Oracle answers are audited against raw source by `bench/audit_xprog_oracle.py`, which does not use Legible. Two replicates per condition, four sessions, no infrastructure failures. Aggregates are in `bench/results/2026-12-05-xprog-spike/`.

| condition | accuracy as run | accuracy, corrected oracle | cumulative input tokens | noncached input | steps | seconds |
|---|---:|---:|---:|---:|---:|---:|
| raw | 0.960 | 0.965 | 3,850,857 | 106,233 | 69.5 | 950 |
| index | 0.960 | 0.948 | 1,934,453 | 75,765 | 52.5 | 697 |

Findings:

- Accuracy was tied. Every run scored full marks on four of the five tasks, including the dead-code and nested-copybook questions. All lost points were on one sub-answer of the call-closure task that was the oracle's fault: the audit regex ignored lowercase CALL literals, so `coblog` and `kanaconv` (C utilities under `cutils/`) were missing from the expected list, and the wording did not say whether C sources count. All four agents found both names. The questions file records the correction; with n=2 and an ambiguous sub-check, the remaining accuracy differences mean nothing.
- The index roughly halved cumulative input tokens (ratio 0.50) and cut wall time by about a quarter, but noncached input fell only about 29%. That is the same size of effect as the single-file screens, not the larger repo-scale advantage this spike was looking for.
- A strong agent answers multi-hop corpus questions from raw source by writing its own scanning scripts. These questions did not make raw exploration fail.
- Two extractor issues surfaced: CALL targets are upper-cased, losing the case of C symbols such as `coblog`; and a cross-section `GO TO` in `ORCGT01` makes Legible mark every later section as entry-reachable, which is conservative but much too loose.
- One raw run attempted a web search (the built-in web tools are denied in this harness); no other audit findings.

## Selector ergonomics check on fresh programs (exploratory)

Two interface changes were tested: repeated `--select` in one invocation and `--evidence` (the source line printed next to each edge, call, flow and copy record), with matching guidance in the agent skill. `bench/build_v3_fresh.py` generates `bench/benchmark_v3_fresh.json`: 15 tasks (60 points) on three large ORCA programs never used in earlier screens (`ORCGJ04`, `ORCGU02`, `ORCGI06`), each expected value asserted against the independent raw-source scanners. The old binary and skill were compared with the new ones in the select condition, two replicates each, twelve Devin CLI sessions (SWE-2.1 Medium), no failures. Per-run rows are in `bench/results/2026-12-05-v3-fresh-select-ergonomics/`.

| interface | accuracy | cumulative input tokens | noncached input | output tokens | steps | seconds | Legible invocations | raw-source commands |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| old | 1.000 | 366,879 | 51,402 | 5,959 | 21.3 | 163 | 6.3 | 5.2 |
| new | 1.000 | 384,345 | 76,707 | 5,719 | 21.3 | 165 | 2.3 | 5.0 |

The changes were adopted (every new-interface run used repeated `--select` with `--evidence`) but did not reduce turns, tokens or time. Run-to-run variance is large (130k to 613k input tokens within the old interface alone), so small differences in either direction are noise. Transcripts show why:

- The agent harness already issues several tool calls in one turn, so separate single-query invocations were already batched. Fewer invocations did not mean fewer turns.
- Agents still grepped the raw source to re-check facts even with the source line shown next to each record.
- Remaining turns went to deriving counts from listings (for example distinct call targets) with `jq` or Python, and to re-reading output the agent had redirected to a file.

## Cheaper-model check: Gemini 3.8 Flash Medium (exploratory)

The fresh-program task set (`bench/benchmark_v3_fresh_weak.json`: same 15 audited tasks, conditions raw and select) was run through Devin CLI with `gemini-3-8-flash-medium`, two replicates, twelve sessions, no failures, no audit findings. The select condition used the multi-query/evidence binary from commit `a32f325`. Per-run rows are in `bench/results/2026-12-05-v3-fresh-gemini-3-8-flash-medium/`.

| condition | accuracy | cumulative input tokens | noncached input | output tokens | steps | seconds |
|---|---:|---:|---:|---:|---:|---:|
| raw | 1.000 | 2,240,526 | 220,091 | 23,207 | 59.2 | 238 |
| select | 1.000 | 1,406,550 | 159,186 | 15,093 | 41.7 | 152 |

The hypothesis that a cheaper model needs the structure to get answers right was not supported: it scored 60/60 in every run of both conditions. Select used 0.63 of the input tokens, 0.70 of the steps and 0.64 of the wall time. At list prices that is roughly $0.28 per run against $0.41 (about a third less); this is an estimate from token counts, not billing data.

## Extractor fixes found by the cross-program audit

- CALL literal targets now keep their case (`coblog`, not `COBLOG`). Across ORCA, 752 call records changed, all case-only.
- A GO TO from a performed range to an earlier procedure no longer makes every later procedure entry-reachable; reachability now continues only to the end of the active performed range, iterated to a fixpoint. Across ORCA this changed 776 procedures in 11 programs (749 `entry+performed` to `performed`, 26 `entry` to `none`, 1 `entry` to `entry+performed`); none went from `none` to reachable. On the ten most-affected programs plus `ORCGS02` and `ORCGKT01`, section-level liveness now matches an independent PERFORM/GO TO closure over the raw source exactly; before the fix Legible had 13 extra live sections across seven of them.

## Stage-0 COBOL-to-Java compiler & unseen mainframe benchmark

Following the architecture in `VISION.md`, Legible was extended with an exact COBOL byte-layout engine (`src/layout.rs`), a deterministic Stage-0 COBOL-to-Java compiler (`src/java.rs`, `legible translate --to java`), and a seeded differential equivalence fuzzer (`legible verify-java`).

### Compiler speed & unseen corpus validation

1. **ORCA production corpus (1,730 programs):**
   - `legible translate --batch`: **1,730 / 1,730 ok, 0 errors** in **6.15 s** wall time (`--jobs 8`).
2. **Unseen external mainframe corpora (held off disk during initial compiler build):**
   - **AWS CardDemo** (`aws-samples/aws-mainframe-modernization-carddemo`, 44 CICS/batch/VSAM/Db2/MQ programs): batch translation took **45.6 ms**; after fixing grammar gaps surfaced by the first pass (decimal `.` coalescing, leading-zero integer normalization, deterministic `HostEnv.currentDate()`, `EXEC SQL` internal dots, `EXEC SQL INCLUDE`, implicit IBM `DFHEIBLK`/`DFHAID`/`DFHBMSCA`/`SQLCA`/`RETURN-CODE`, anonymous `<entry>` blocks, `OCCURS min TO max DEPENDING ON`, `FILE STATUS`, hex `X'...'` literals, verbose English relational operators, and `USAGE DISPLAY` raw byte reads in `DISPLAY`/`STRING`), **44 / 44 programs compiled with `javac` and passed `verify-java --runs 200` with 0 unhandled statements**.
   - **IBM CICS GenApp** (`cicsdev/cics-genapp`, 31 CICS + Db2 insurance programs): batch translation took **23.4 ms**; **31 / 31 programs compiled with `javac` and passed `verify-java --runs 200` with 0 unhandled statements**.

### Head-to-head COBOL-to-Java agent benchmark on unseen programs

Unlike earlier read-only structural Q&A benchmarks where raw agents hit the 100% accuracy ceiling with `grep`, translating COBOL into standalone, idiomatic Java exposed a decisive correctness, speed, and token gap.

`bench/run_translate_bench.py` evaluated `swe-2-1-medium` in isolated workspaces across three unseen AWS CardDemo programs with zero unresolved copybooks (`CSUTLDTC`, `CBACT01C`, `CBEXPORT`), two conditions (`raw` vs `legible` Stage-0 + `manifest.json` + `verify-java --standalone-candidate`), two replicates each (12 sessions). Every candidate was checked statically to forbid `Stage0Program` references or state-machine copy-paste, compiled with OpenJDK 24, and graded on **2,000 held-out fuzz inputs (`--seed 99999`)** comparing `LINKAGE` bytes, `RETURN-CODE`, and `CALL`/`WRITE`/`DISPLAY` side-effect traces bit-for-bit. Aggregates are in `bench/results/2026-12-06-unseen-java-translate/`.

| condition | `javac` compile rate | 100%-equivalent programs | mean held-out pass rate (2,000 runs) | cumulative input tokens | noncached input tokens | output tokens | steps | wall seconds |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw` | 1.000 (6/6) | **0.000 (0/6)** | **0.085** | 1,147,949 | 104,183 | 35,126 | 33.2 | 935.0 |
| `legible` | 1.000 (6/6) | **1.000 (6/6)** | **1.000** | **901,704** | **74,099** | **10,349** | **25.3** | **204.4** |

Key findings:

1. **Silent translation bugs in `raw` (`0/6` exact vs `6/6` exact with `legible`):** Every `raw` translation compiled cleanly with `javac` and looked idiomatic, yet all six failed held-out behavioral equivalence:
   - `CSUTLDTC` (`0/2000` in both replicates): missed group-level `MOVE WS-DATE-TO-TEST TO WS-DATE` byte semantics (which copies the 2-byte binary VSTRING length prefix) or mis-sized the ODO buffer passed to `CALL "CEEDAYS"`.
   - `CBACT01C` (`503/2000` = `25.15%` in both replicates): passed only on immediate-EOF inputs; on non-empty files, Java `new byte[80]` left `0x00` NUL bytes in `CODATECN-REC`'s trailing `FILLER PIC X(38)` instead of COBOL `0x20` spaces on `CALL "COBDATFT"`.
   - `CBEXPORT` (`5/2000` = `0.25%` in both replicates): passed only on empty-EOF runs and mis-packed `COMP-3` / `REDEFINES` export record bytes on every exported record.
2. **Large speed & output-token gains:** With Stage-0 Java + `manifest.json` + instant `verify-java` counterexample feedback, agents finished **4.58x faster** (`204.4 s` vs `935.0 s`), generated **3.39x fewer output tokens** (`10,349` vs `35,126`), used **28.9% fewer noncached input tokens**, and **21.5% fewer cumulative input tokens**.
3. **Two-way auditing caught a Stage-0 `DISPLAY` bug before final scoring:** Initial diff inspection showed `CBEXPORT/raw` formatting `PIC 9(02)` month `03` as `"03"` while `Stage0Program` stripped leading zeros via `BigDecimal` (`"3"`). That `Stage0Program` bug was fixed (`USAGE DISPLAY` fields now emit raw display bytes in `STRING`/`DISPLAY`), all `raw` runs were re-graded against the corrected `Stage0Program`, and `CBACT01C`/`CBEXPORT` `legible` runs were re-executed against the corrected reference.
4. **Scope caveat:** Behavioral equivalence is measured relative to `Stage0Program`'s deterministic semantics on self-contained programs (`0` unresolved copybooks). Programs depending on absent external middleware copybooks (such as IBM MQ `CMQODV`) still require resolving those external definitions first.

### External-compiler (`cobc 3.2.0`) audit & frozen-holdout benchmark

Auditing the AWS CardDemo translation benchmark above identified four confounders: (1) `Stage0Program` acted as its own oracle rather than an independent COBOL compiler, (2) compiler bugs had been fixed on CardDemo files prior to running the benchmark, (3) `EquivalenceHarness` included ~30% malformed/undefined-behavior bytes, and (4) `raw` had zero executable sample I/O tests while `legible` had a 500-run fuzzer.

To test without any of those confounders (`bench/run_cobc_bench.py`, results in `bench/results/2026-12-06-cobc-external-oracle/`):

1. **Compiler hardened against GnuCOBOL `3.2.0` (`cobc`) then frozen (`a8ed015`):** Before selecting benchmark targets, `Stage0Program` was tested against native `cobc` across 14 pure `LINKAGE` banking rule modules (`2,800 / 2,800` = `100.0%` bit-for-bit matches after fixing `EXIT PARAGRAPH` reachability, level-`01` `REDEFINES` shared buffers, ASCII zoned-decimal signs, abbreviated combined conditions, nested `END-EVALUATE`, and byte-level `IS NUMERIC`), plus a 25-case batch file differential test in `tests/java_translate.rs`. `src/` was then frozen at `a8ed015`.
2. **Untouched targets & native `cobc` sole judge:** Three untouched modules never opened during compiler work (`COMP-FARES` 31 lines free-format, `DATEUTIL` 293 lines, `OFACSCRN` 513 lines) were compiled with native `cobc 3.2.0` and evaluated on **200 held-out valid-domain inputs (`--seed 99999`)**. Out of the box, frozen `Stage0Program` matched `cobc` **200/200 (100%)** on `COMP-FARES`, **200/200 (100%)** on `DATEUTIL`, and **0/200 (0%)** on `OFACSCRN`.
3. **Fair executable smoke tests in both conditions:** Both `raw` and `legible` received `SmokeTests.java` + `smoke_cases.txt` with **5 real `cobc`-generated input/output cases**, ran on `swe-2-1-high` at 2-worker concurrency, and had zero denied web/root tool calls (`web_tool_calls = 0`, `denied_root_references = 0` across all completed runs).

| condition | completed runs | `cobc` 100%-exact (all 6 runs) | `cobc` pass rate (completed) | cumulative input tokens | noncached input tokens | output tokens | steps | mean wall sec (completed / incl. 1800s timeout) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `raw` (+ 5 `cobc` smoke cases) | 5 / 6 *(1 timeout @ 1800s)* | **5 / 6 (83.3%)** | 1.000 (5/5) | **3,115,085** | 146,726 | **34,812** | 59.8 | 978.5 s / 1,115.4 s |
| `legible` (+ Stage-0 + `verify-java` + 5 `cobc` smoke cases) | **6 / 6 (100%)** | **6 / 6 (100.0%)** | **1.000 (6/6)** | 4,267,218 | **135,624** | 35,669 | 60.3 | **938.2 s / 938.2 s** |

What comparing the two translation benchmarks shows:

1. **Executable I/O feedback explains most of the `0/6 -> 5/6` jump in `raw`:** When `raw` had no executable oracle (CardDemo CICS/VSAM programs that cannot compile under laptop `cobc`), `raw` failed silently on `6/6` runs (`8.5%` pass rate). When `raw` was given even **5 real `cobc` byte-level test cases** (`SmokeTests.java`) on pure subprograms, `swe-2-1-high` caught its own layout bugs and hit `200/200` on all 5 runs that finished within 30 minutes (`OFACSCRN/raw/rep1` timed out at `1,800 s`).
2. **The "Fixer + Cleaner" loop survived a broken Stage-0 (`OFACSCRN`):** Even though frozen `Stage0Program` scored `0/200` against `cobc` on the 513-line `OFACSCRN` module, both `legible` replicates (`rep1` and `rep2`) detected the mismatch against `SmokeTests.java` (`cobc`), fixed the logic, and scored **`200/200` (100%)** on the 200 held-out `cobc` inputs without timing out.
3. **Small-to-medium pure COBOL subprograms do not save cumulative tokens when `raw` already has `cobc` tests:** On 31–513 line modules, keeping `Stage0Program.java` and `manifest.json` in context across ~60 `swe-2-1-high` steps increased cached cumulative input tokens (`4.27M` vs `3.12M`) while slightly reducing non-cached input tokens (`135.6k` vs `146.7k`, `-7.6%`) and avoiding the 30-minute timeout (`938 s` vs `1,115 s` including timeout). On the 31-line `COMP-FARES`, `legible` was pure overhead — matching the earlier ORCA finding on small files.
4. **Where Legible's real advantage sits:** Legible's large accuracy (`0/6 -> 6/6`) and speed (`4.58x`) win occurs when **no standalone `cobc` executable exists** — mainframe CICS, VSAM, DB2, and multi-file batch programs where `Stage0Program` + `HostEnv` synthesize an executable byte-level reference and fuzz harness that `raw` agents otherwise lack.

#### Cross-model isolation on `OFACSCRN` (`swe-2-1-high`, `swe-2-1-medium`, `claude-sonnet-5-5-medium`)

To isolate whether `raw`'s jump from `0/6` (CardDemo) to `5/6` (`cobc` holdout) came from upgrading the model (`swe-2-1-medium -> swe-2-1-high`) or from giving `raw` 5 executable `cobc` smoke tests (`SmokeTests.java`), `OFACSCRN` (513 lines, where frozen `Stage0Program` scored `0/200` vs `cobc`) was also run on `swe-2-1-medium` and `claude-sonnet-5-5-medium` (`bench/results/2026-12-06-ofacscrn-cross-model/summary.json`):

| model | condition | held-out `cobc` pass | cumulative input tokens | noncached input tokens | output tokens | steps | wall seconds |
|---|---|---:|---:|---:|---:|---:|---:|
| `swe-2-1-high` | `raw` (rep1 / rep2) | `0/200` (timeout) / **200/200** | — / 3,070,448 | — / 104,240 | — / 45,263 | — / 56 | 1,800.0 / 1,099.3 |
| `swe-2-1-high` | `legible` (rep1 / rep2) | **200/200** / **200/200** | 6,946,421 / 4,715,719 | 164,117 / 139,303 | 52,484 / 36,438 | 72 / 56 | 1,537.9 / 914.2 |
| `swe-2-1-medium` | `raw` | **200/200 (100.0%)** | 2,475,720 | 84,904 | 44,518 | 54 | 1,251.5 |
| `swe-2-1-medium` | `legible` | **200/200 (100.0%)** | 5,022,295 | 129,783 | 43,091 | 62 | **881.9** |
| `claude-sonnet-5-5-medium` | `raw` | **200/200 (100.0%)** | **671,885** | **70,812** | **16,575** | **20** | **134.0** |
| `claude-sonnet-5-5-medium` | `legible` | **197/200 (98.5%)** | 1,210,065 | 90,762 | 17,069 | 26 | 163.6 |

Conclusions from the cross-model check:

1. **Executable I/O tests — not model tier — drove `raw`'s jump:** `swe-2-1-medium` in `raw` also achieved `200/200` once given 5 `cobc` golden tests (`SmokeTests.java`), proving that executable byte-level feedback was the missing ingredient in the earlier CICS/VSAM experiment.
2. **An imperfect Stage-0 can contaminate a fast model:** `claude-sonnet-5-5-medium` solved the 513-line `OFACSCRN` module from raw COBOL + 5 `cobc` smoke tests in **134 s** (`20` steps, `672k` cumulative input tokens) at **200/200 (100%)**. When handed the buggy `Stage0Program` (`0/200`), it fixed the cases covered by `SmokeTests` (`5/5`) but inherited one subtle Stage-0 edge case (`197/200` = `98.5%`) and spent `+30 s` / `+80%` cumulative tokens reconciling the two.
3. **Clear product boundary:** When `cobc` compiles a standalone COBOL module natively, generating `cobc`-backed golden tests + byte-offset `Codec` wrappers directly is strictly better than putting an unverified Stage-0 translation in context. Stage-0 Java earns its keep specifically on **non-`cobc` mainframe code** (`EXEC CICS`, `EXEC SQL`, VSAM, z/OS batch) where no offline COBOL executable exists to generate golden I/O.

### `--black-box` mode: precompiled `oracle.jar` + compact `layout.txt` (3-way token & contamination ablation)

To test whether hiding `Stage0Program.java` and `manifest.json` saves context tokens while preserving `100%` accuracy (and eliminating Stage-0 source contamination), `legible translate --black-box` emits only a compact `layout.txt` (~6–10 KB, synthetic `DFH*`/`EIB*`/`SQLCA` registers stripped), a precompiled `oracle.jar`, and a concise `≤ 6`-line `verify-java` counterexample printer. In the benchmark workspace, `tools/legible` is wrapped in a verifier-only shim so the agent physically cannot invoke `translate` to regenerate `Stage0Program.java` (discovered in a pilot run where one agent explicitly tried to bypass the black box).

Controlled 3-way run on `swe-2-1-medium` across `CBACT01C`, `CBEXPORT`, and `CSUTLDTC` (`bench/results/2026-12-06-blackbox-3way/summary.json`, 2,000 held-out valid-domain inputs per program, `--seed 99999`):

| condition | 100% exact | held-out pass mean | noncached input mean | cumulative input mean | output tokens mean | steps mean | wall seconds mean |
|---|---:|---:|---:|---:|---:|---:|---:|
| `raw` | `0/3` (`0%`) | `8.42%` | 127,058 | **893,757** | 30,312 | 28.0 | 853.9 |
| `legible` (verbose `Stage0Program.java`) | **`3/3` (`100%`)** | **`100.00%`** | 106,662 | 976,518 | **11,515** | **26.0** | **260.9** |
| `blackbox` (`oracle.jar` + `layout.txt`) | **`3/3` (`100%`)** | **`100.00%`** | **97,667** | 1,414,787 | 18,065 | 38.3 | 484.3 |

Per-program breakdown:

| program | condition | held-out pass | noncached input | cumulative input | output tokens | steps | wall seconds |
|---|---|---:|---:|---:|---:|---:|---:|
| `CBACT01C` | `raw` / `legible` / `blackbox` | `25.15%` / **`100%`** / **`100%`** | 91,027 / 90,971 / **66,096** | 1,422,195 / **847,867** / 1,685,488 | 43,845 / **11,296** / 19,132 | 34 / **22** / 43 | 1,151 / **251** / 441 |
| `CBEXPORT` | `raw` / `legible` / `blackbox` | `0.10%` / **`100%`** / **`100%`** | 236,631 / 106,595 / **84,361** | **734,295** / 1,472,867 / 1,749,193 | 29,189 / **15,786** / 22,674 | **26** / 31 / 39 | 995 / **269** / 584 |
| `CSUTLDTC` | `raw` / `legible` / `blackbox` | `0.00%` / **`100%`** / **`100%`** | **53,516** / 122,419 / 142,543 | **524,780** / 608,819 / 809,679 | 17,902 / **7,462** / 12,389 | **24** / 25 / 33 | 416 / **262** / 428 |

What the ablation shows:

1. **Zero Stage-0 source exposure still achieves `3/3` (`100%`) byte-exact equivalence** (`raw` again got `0/3`, reproducing the exact `25.15%` / `0.10%` / `0.00%` failures), while remaining **`1.76×` faster** (`484 s` vs `854 s`) and using **`40.4%` fewer output tokens** (`18,065` vs `30,312`) and **`23.1%` fewer noncached input tokens** (`97,667` vs `127,058`) than `raw`.
2. **Noncached input dropped (`-8.4%` overall vs verbose `legible`, and `-27.3%` / `-20.9%` on the two larger batch programs `CBACT01C` and `CBEXPORT`), *but* cumulative cached input rose `+44.9%` (`1.41M` vs `977k`):** without `Stage0Program.java` as a literal cheat sheet for subtle COBOL edge cases (`INITIALIZE` FILLER retention, `OCCURS DEPENDING ON` buffer mutation, `COMP-3` formatting), `swe-2-1-medium` needed **`+12.3` extra `edit -> verify-java` debug turns** (`38.3` vs `26.0` steps), and `N` extra turns multiply cached history linearly even when per-turn context is smaller.
3. **Practical rule for the two modes:** `--black-box` is the **clean-room / anti-contamination mode** (guarantees genuinely authored Java from COBOL source alone, prevents inheriting Stage-0 edge-case quirks on strong models like Sonnet 5.5, and cuts noncached prompt bytes on large files); default verbose mode is faster when Stage-0 is trusted (`0` unhandled statements) because reading mechanical edge-case code once beats discovering 4–5 edge cases one counterexample per turn.

## Compositional cage check: does a single-file pass survive the real EOD pipeline? (exploratory, not preregistered)

Question: if a Java candidate passes `verify-java` in isolation, does the program still behave correctly inside the system that calls it? Tested on `corpora/core-banking` with `CTRRULE` (CTR determination, called by batch step `08A CTRSCAN`) against the full 32-step EOD cycle through `GLRECON`. Harness and raw results: `bench/compositional/`, `bench/compositional/results/2026-12-08-ctrrule/`.

Method: 159 mechanical mutants of `CTRRULE.cbl` (relational swaps, literal/constant +1, Y/N flips, statement deletion); all compiled under GnuCOBOL 3.2 (BDB). Each mutant's Java candidate is `legible translate` of the mutated COBOL. Four judges per mutant: the bank's own `UTCTRRUL` unit tests under cobc; the isolated cage (stock mock and fuzzer, 2,000 runs); a coupled cage (2,000 runs, `CALL 'DATEUTIL'` routed to a hand-written callee that is byte-identical to cobc on 13 edge-case vectors, plus two upstream input contracts: valid business dates, and 1–4 cash items drawn from the bank's real input-day amounts); and a full EOD run with the mutant swapped in, compared byte-exact over 61 logical output sections (BDB masters dumped as sorted records, wall-clock times masked). Two baseline EOD runs are identical; the unmutated control passes all four judges.

Of 159 mutants, **114 change real EOD output** (the CTR filing file `ctrfile.dat` in 92 of them and only the CTR scan report `ctrscan.rpt` in the other 22; alerts and the EOD control report in most; 6 crash EOD and change 41 downstream sections including GL, loans and statements).

| judge | EOD-changing mutants caught (of 114) |
|---|---:|
| isolated `verify-java` cage | **10** (8.8%) |
| `UTCTRRUL` unit tests | 93 (81.6%) |
| coupled cage (real callee + upstream contracts) | **113** (99.1%) |

Why the isolated cage misses 91%:

1. **The CALL mock never answers.** `CTRRULE` validates its business date through `CALL 'DATEUTIL'` before any business logic. `HostEnv.call` only perturbs bytes 0–7 of each argument; `DTU-RESULT-FLAG` is byte 40 and stays a space after `INITIALIZE`, so every fuzz run returns RC 12. A probe over 8,000 runs (default and `--valid-only`, 4 seeds) found **0** runs past `1000-INITIALISE`; a candidate with all four business paragraphs deleted passes 10,000/10,000 under `--standalone-candidate`.
2. **The fuzzer's value domain is blind to the program.** `PIC 9(08)` "dates" are random digits (almost never valid YYYYMMDD); valid-random numerics are capped at 999,999 in the lowest digit (≤ $9,999.99 for `S9(13)V99`, below the $10,000 threshold under test); 82% of `PIC 9(03)` item counts fall outside 1–100.
3. **Stage-0 is itself wrong on the callee.** Stage-0 Java for `DATEUTIL` returns invalid for every real date, including the seeded business date `20260930` (cobc returns valid). `src/java.rs` supports only `NUMVAL`, `NUMVAL-C`, `LENGTH`, `CURRENT-DATE`, `WHEN-COMPILED`, `UPPER-CASE`, `LOWER-CASE`, `TRIM`; any other intrinsic silently becomes `0` (numeric context) or its raw argument (string context), while `translate` reports `unhandled=0`. In core-banking this covers `TEST-DATE-YYYYMMDD`, `INTEGER-OF-DATE`, `DATE-OF-INTEGER`, `MOD` and 125 uses of `TEST-NUMVAL`; 377 of 546 programs call `DATEUTIL`. Coupling a callee is only as good as the callee's oracle.

A hand-picked ladder (6 mutants) shows each coupling ingredient is necessary: correct callee alone 0/6; callee + valid dates 3/6; callee + dates + real amounts 6/6; real amounts with the stock mock 0/6.

**The coupled cage's one miss is cross-call state.** Mutant `019` deletes `MOVE 0 TO WS-BRANCH-COUNT`. COBOL keeps `WORKING-STORAGE` between `CALL`s in a run unit, so one customer's branch count leaks into the next and later customers are filed with `CTR-MULTI-BRANCH-FLAG = Y`. It changes `ctrfile.dat` and `alerts.dat` on the bank's real input day, yet passes both cages and all 22 unit tests. The cage cannot see it by construction: `Stage0Program.execute` calls `ctx.storage.clear()` and every harness run uses a fresh context, so both oracle and candidate start each call from pristine storage. The same blind spot would accept an idiomatic Java rewrite that keeps (or forgets to reset) instance state across calls. `bench/compositional/XCALL.cbl` reproduces it with two sequential calls.

Other observations:

- The coupled cage is stricter than today's EOD: 27 mutants it kills leave EOD output unchanged (mostly paths this caller never exercises, for example `CTRSCAN` already `INITIALIZE`s the parameter block). That is conservative, not unsafe, but costs agent turns.
- The coupled cage loses the error paths: 11 mutants in invalid-count / invalid-date handling are killed only by the isolated cage. Running both cages together misses only `019` plus 7 mutants that change no observable output.
- The coupled cage caught 20 EOD-changing mutants that the bank's own unit tests let through.
- An earlier version of this harness under-reported EOD changes: `alerts.dat` has no trailing newline and macOS `awk` drops binary lines, so section diffs silently came back empty. Snapshots are now one file per section compared with `diff -rq`. Results above are from the corrected run.

Limits: one module and one input day; mechanical mutants rather than real agent rewrites; the coupled callee is hand-written and covers only the three `DATEUTIL` functions `CTRRULE` uses; the amount contract samples real values rather than reading the upstream `TRANPOST` dataset.

### Sequential cage: closing the cross-call gap

At this point the sequential cage used two harness-level changes (`patch-sequence.pl`, and `persist-storage.pl`, which was later removed when the translator took over run-unit state; see "Run-unit state fixed in the translator"), applied identically to oracle and candidate: generated `execute()` initialises `WORKING-STORAGE` only when storage is empty (COBOL run-unit semantics), and `SEQUENCE=K` makes each fuzz run K successive calls against one persistent storage, with fresh linkage per call and a full comparison after every call. Same contracts and callee as the coupled cage; K = 4.

| judge | EOD-changing mutants caught (of 114) |
|---|---:|
| coupled cage | 113 |
| **sequential cage** | **114** |

- It kills `019` at run 0, call 1: the first point where leaked state can show.
- The unmutated control still passes, so persistent storage introduces no false alarm on correct code.
- Exactly two verdicts differ from the coupled cage: `019` (the target) and `139`. `139` (`IF CTP-OVER-THRESHOLD = 'Y'` → `> 'Y'`) leaves the wrong decision text for exempt MSB customers over the threshold. That's a real behaviour change in a field no EOD output carries, found because four calls per run gives four times as many input combinations, not because of state.
- No coupled-cage kill was lost.
- Isolated + sequential together leave 6 survivors, none of which change EOD output. Three are equivalent in practice (`061`, `079`, `155`). Three are untested error paths: item count 101 accepted (`027`), and the RC 04 for an invalid debit/credit code (`045`, `046`), which no judge, unit test or EOD input exercises.

A rerun of the full harness reproduced the first seven columns of every row byte-for-byte.

What this does not yet show: sequences are four independent fuzz calls, not orderings taken from `CTRSCAN`'s per-customer loop, and the persistence fix lives in the bench, not in `src/java.rs`. A Stage-0 that models run-unit storage (honouring `IS INITIAL` and `CANCEL`) is the product change this points to.

### Second module: GLDERIVE

`GLDERIVE` maps transaction codes and account categories to GL accounts (a large `EVALUATE` table plus a `SEARCH` of the chart of accounts for override GLs). It has two EOD callers using different modes: `GLEXTR` (step 19A, transaction mode, consumes debit/credit GL, cost centres, suspense flag) and `GLRECON` (19C, category mode, consumes only the customer GL). It calls nothing, so the mock-callee factor is absent.

The harness is now parameterised by module (`MODULE=GLDERIVE`, configs in `bench/compositional/modules/`). The upstream contract is generic rather than hand-picked: a tracing build of the module records the linkage input at its boundary during a real EOD run (170 calls, 135 distinct: 131 from `GLEXTR`, 39 from `GLRECON`), and the coupled cage rebuilds each run's input from one recorded block, taking each field from a different recorded block with 30% probability. The refactored harness reproduces the committed CTRRULE rows exactly on the five checked rows.

109 mechanical mutants; **78 change EOD output** (GL journal 73, trial balance and `glbal` master 69, GLEXTR report 63, `GLRECON` report 42).

| judge | EOD-changing mutants caught (of 78) |
|---|---:|
| isolated cage | **19** (24%) |
| `UTGLDERI` unit tests | 53 (68%) |
| coupled cage (recorded contract) | **78** (100%) |
| sequential cage | **78** (100%) |

- With no callee involved, the isolated cage still misses 76%: its inputs rarely line up a valid function code, a valid `D`/`C` and a real transaction code in the same run.
- The coupled cage caught 25 EOD-changing mutants the unit tests missed.
- Sequential and coupled verdicts are identical on all 109 (GLDERIVE keeps no meaningful state), so sequencing added no false alarms here.
- Isolated-only kills (12, no EOD change today) are the error and suspense paths (invalid function, unknown category) and the override-GL path, none of which the recorded day exercises.

**What both cages miss: valid inputs the recorded day never contained.** Isolated + sequential leave 12 survivors, all with no EOD change today, and 4 of them fail the unit tests:

- 5 deleted table rows for codes absent from both the input data and the 170 recorded calls (`WFLT`, `WPEN`, `DRFD`, `DCOF`, `WESC`). Two are caught by the unit tests.
- 5 mutants in the override-GL `SEARCH`. The override field is blank in all 170 recorded calls. Two are caught by the unit tests.
- 2 that remove the "offset not mapped" marker for unrecognised codes, which would post unknown codes with a blank GL account instead of suspense.

A recorded contract certifies equivalence on the behaviour the estate exercised on the recorded day, plus recombinations of it; field-wise recombination cannot invent a transaction code nobody used. Covering tomorrow's inputs needs the contract to draw from the domain of valid values (reference data such as the transaction-code catalogue and chart of accounts), not only from observed traffic.

Across both modules (268 mutants, 192 changing EOD output): the isolated cage caught 29 (15%), the unit tests 146 (76%), the sequential cage 192 (100%).

### Domain contract from reference data, and a second Stage-0 state bug

`patch-domain-contract.pl` adds a contract on top of the recorded one: per run, each field group has a 30% chance of being redrawn from the estate's reference data, which is independent of the module under test. For GLDERIVE (`results/2026-12-08-glderive-domain/domain.txt`):

- transaction code and debit/credit direction as one group, from the `TRANCODE.cpy` catalogue (38 codes)
- product code and account category as one group, from `data/seed/products.psv`
- ownership type from the `ACCTREC.cpy` 88-levels
- override GL from the `GLCHART.cpy` chart of accounts, or blank

Grouped fields move together, so upstream invariants hold. Each group also has an invalid class, drawn 15% of the time the group is replaced: an unknown code, a wrong direction, an unknown product, a GL not in the chart.

Building it exposed a second Stage-0 state bug. Serial `SEARCH` codegen (`src/java.rs`, `for (int pos = 1; ...)`) always restarts at entry 1, while COBOL's serial `SEARCH` starts at the index's current value; and `INDEXED BY` values live in a per-call `ExecState` map, so they never persist between CALLs either. Mutant `063` deletes `SET GLC-IDX TO 1`: under cobc, a second override lookup in the same run unit starts mid-table and returns reason `SOVR` (`bench/compositional/XGLD.cbl`: overrides `2010` then `1010`), but Stage-0 reference and candidate both restart at 1 and agree. At the time, `persist-storage.pl` was extended to persist index values and start serial `SEARCH` from the current index; both behaviours later moved into the translator. 51 of 546 core-banking programs use `SEARCH`. CTRRULE results are unchanged by this patch (checked on `000`, `019`, `139`).

GLDERIVE, recorded + domain contract, 109 mutants:

| judge | EOD-changing mutants caught (of 78) | all mutants caught (of 109) |
|---|---:|---:|
| isolated cage | 19 | 35 |
| unit tests | 53 | 65 |
| coupled cage | 78 | 108 |
| **sequential cage** | **78** | **109** |

- Compared with the recorded-only run, 24 verdicts changed, all from pass to kill and none the other way. They are the 12 survivors, plus the 12 error, suspense and override-path mutants that only the isolated cage reached before (the invalid class now covers them). The coupled cage misses only `063`, which needs cross-call index state.
- The control passes every judge. A cage compares a candidate with the reference translation, so it cannot reject a candidate that behaves identically; the 31 kills with no EOD change today are real behaviour differences on inputs the recorded day did not contain, not false alarms.
- Non-cage columns (compile, unit tests, EOD) match the recorded-only run exactly.

Across both modules (268 mutants, 192 changing EOD output): isolated cage 29 (15%), unit tests 146 (76%), sequential cage 192 (100%). With the domain contract on GLDERIVE, the sequential cage also rejects every GLDERIVE mutant that changes behaviour on inputs outside the recorded day.

### Run-unit state fixed in the translator

`legible translate` now models COBOL run-unit state, so every Stage-0 project gets it, not only the bench cages:

- `execute()` initialises `WORKING-STORAGE` on the first call only; reusing a `ProgramContext` across calls models one run unit. Programs declared `PROGRAM-ID. X IS INITIAL` (parsed into `Program.is_initial`) still reinitialise on every call.
- `INDEXED BY` values live in `ProgramContext.indexes` instead of per-call `ExecState`, so they persist with storage.
- Serial `SEARCH` starts at the index's current value and, when it finds nothing, leaves the index past the last occurrence. `SEARCH ALL` is unchanged.

Regression test `run_unit_state_persists_across_calls_unless_is_initial` (`tests/java_translate.rs`) drives three calls through a counter and a serial `SEARCH`, for a normal and an `IS INITIAL` program, and matches GnuCOBOL 3.2 byte-for-byte (`B001Y A002N C003N` and `B001Y A001Y C001Y`); against the previous translator it fails (`B001Y A001Y C001Y` for the normal program). All 39 tests pass. `verify-java` still passes on all 44 CardDemo programs (including the `IS INITIAL` programs `COACCT01` and `CODATE01`) and all 31 GenApp programs. The harness's single-call fuzz runs are unaffected because each run builds a fresh context.

`bench/compositional/persist-storage.pl` is removed; the sequential cage now relies on the translator and only adds `SEQUENCE=K` (which carries storage and index values between calls). Re-judging representative rows with the native fix reproduced the committed results exactly (CTRRULE `000`, `003`, `019`, `022`, `131`, `139`; GLDERIVE domain run `000`, `052`, `063`, `064`, `097`).

### Intrinsic functions fixed in the translator

Previously only `NUMVAL`, `NUMVAL-C`, `LENGTH`, `CURRENT-DATE`, `WHEN-COMPILED`, `UPPER-CASE`, `LOWER-CASE` and `TRIM` were implemented; any other intrinsic silently became `0` (numeric context) or its raw argument (alphanumeric context), and conditions such as `IF FUNCTION TEST-DATE-YYYYMMDD(X) NOT = 0` were compiled as alphanumeric comparisons. Now:

- Implemented with GnuCOBOL 3.2 semantics: `MOD`, `REM`, `INTEGER`, `INTEGER-PART`, `INTEGER-OF-DATE`, `DATE-OF-INTEGER`, `TEST-DATE-YYYYMMDD`, `TEST-NUMVAL`, `TEST-NUMVAL-C`, `BYTE-LENGTH`. Arguments split on commas or at operand boundaries (`MOD(A B)`).
- Operand classification knows each intrinsic's result type, so numeric intrinsics compare numerically.
- Any intrinsic the translator does not implement is recorded as unhandled (`translate` reports it, `manifest.json` lists it) and traced at run time, instead of silently substituting a value.
- `STRING` and `DISPLAY` operands keep `FUNCTION name(args)` together. Before, `STRING CUST-ID ' ' FUNCTION TRIM(CUST-LAST-NAME) ...` (core-banking `ACCTINQ` and 42 similar sites) wrote the literal text `TRIM` instead of the trimmed name; the new unhandled reporting is what surfaced it.

Verification: a differential program applying every new intrinsic to file records matched native cobc on all 2,800 lines of the sample used while writing the `TEST-NUMVAL` rules, then on all 8,000 lines of an independent sample (1,000 arithmetic, 1,500 dates, 500 day numbers, 5,000 numeric strings) with no further changes. Stage-0 `DATEUTIL` now matches cobc on the 13 edge-case vectors where it previously called every date invalid. Test `intrinsics_match_cobc_and_unknown_intrinsics_are_reported` pins cobc-derived values and checks that `FUNCTION RANDOM` is reported. All 40 tests pass; `verify-java` still passes on CardDemo 44/44 and GenApp 31/31.

Remaining reported (not silent) intrinsic sites: core-banking 0, CardDemo 0, GenApp 1 (`RANDOM`, no deterministic equivalent), ORCA 20 (`BYTE-LENGTH` with arguments the translator cannot resolve, `CONCATENATE`, `SUBSTITUTE`, and one `TRIM` in numeric context).

### Numeric editing and the step budget fixed in the translator

Two more silent-wrong-output bugs found while testing intrinsics:

**Numeric-edited pictures.** Four separate defects:

- `expandPicture` repeated the `(` itself for `X(n)`, so `-(7)9.99` printed `(((((((`.
- Floating insertion strings (`----9.99`, `+++,++9.99`, `$$$,$$9.99`) were not implemented: `+`/`-` were single sign characters and only `9 Z *` were digit positions, so `--------9.99` turned `16636.32` into `6.32`.
- The PIC collectors (`layout.rs` and the structural `parse.rs`) stopped at the first `.` token, cutting pictures with a decimal point followed by non-digits: `$(5)9.99-` became `$(5)9`, `***,***.**` became `***,***`.
- Pictures whose only digit positions are a floating string (`----.--`) were classified alphanumeric, and `CR`/`DB` fields were one or two bytes short.

`writeNumericEdited` now implements floating insertion (`+ - $`), zero suppression ending at the first non-zero digit or the decimal point, insertion characters `, B 0 /`, fixed `+ -` and `CR`/`DB`, and the all-zero blank/asterisk cases. GnuCOBOL shows a trailing fixed sign when the value is non-zero one decimal place beyond the picture's scale (`-0.004` into `9.99-` gives `0.00-`) but leading signs and `CR`/`DB` only when the truncated value is non-zero; both are modelled. Differential runs against cobc: 672 pairs (28 pictures × 24 values) and 192 pairs (16 sign-edge pictures × 12 values) match except 5 pairs where the value overflows the field, where GnuCOBOL's zero suppression is inconsistent across pictures and the COBOL standard leaves the result undefined. Test `numeric_edited_pictures_match_cobc` fails on the previous translator.

**Silent step limit.** Stage-0 stopped every call at a hard-coded 25,000 statements, and `PERFORM ... UNTIL` loops at 100,000 passes, returning RC 0 either way; an 8,000-record batch run stopped after 2,157 output lines with no signal. The budget is now `ProgramContext.maxSteps`: 25,000 for fuzz runs, 100,000,000 for `--disk-run` (override with `--max-steps N`). Hitting it, including the loop guard, sets `stepBudgetExhausted`, records a trace entry, and makes the disk runner exit 1 with `disk-run error=step-budget-exhausted`. The 8,000-record run now completes and matches cobc on every line. Test `step_budget_exhaustion_is_reported_not_silent`.

All 42 tests pass; `verify-java` still passes on CardDemo 44/44 and GenApp 31/31; re-judged benchmark rows match the committed results.

### STRING fixed in the translator

`STRING` used only the sources ahead of the first `DELIMITED` phrase, ignored the delimiter, and overwrote the whole target with space padding. 130 STRING statements in core-banking and CardDemo have more than one phrase, so every one of them dropped text. Now every phrase is concatenated, each source is cut at the first occurrence of its delimiter (`SIZE` takes it whole), text is transferred from the pointer and stops at the end of the target, the rest of the target is left unchanged, and `WITH POINTER` is read and updated. `ON OVERFLOW` branches (none in the corpora) are reported as unhandled rather than dropped. A quoted `','` is now a literal in `STRING` and `DISPLAY` operand lists, not a separator. Test `string_statement_matches_cobc` covers multiple phrases, literal, identifier, figurative, multi-character and absent delimiters, an unfilled target, truncation, pointer continuation and an out-of-range pointer; it matches GnuCOBOL 3.2 and fails on the previous translator.

### Third module with only automatic contracts: PAYLIMIT

`PAYLIMIT` (payment limits and approvals, called by `PAYPROC` at EOD step 03) is structurally different again: packed-decimal amounts and limits, three serial `SEARCH` tables, segment and corporate branches, and a `CALL 'DATEUTIL'` (days between). Its cages use nothing hand-picked:

- Boundary recording is now hex (`FUNCTION HEX-OF` of the linkage prefix), so recorded contracts work for COMP-3 and binary fields. It recorded 13 real calls. Re-recording GLDERIVE in hex decodes to exactly the committed text recording, and re-judged GLDERIVE rows are unchanged.
- The domain comes from reference data: pay types from the `PLMPARM` 88-levels, segments from `customers.psv`, account open dates from `accounts.psv`, the seeded business date, and beneficiary countries from `payments.psv`, each with an invalid class.
- `CALL 'DATEUTIL'` is coupled through Legible's own Stage-0 translation of `DATEUTIL` (`CALLEE_MODE=translated`, one persistent callee context per run), which the intrinsic fixes made correct. No hand-written stand-in.

145 mutants; **42 change EOD output** (the payment master and report in all 42; postings, statements and structuring reports in most).

| judge | EOD-changing mutants caught (of 42) | all mutants caught (of 145) |
|---|---:|---:|
| isolated cage | 39 | 100 |
| `UTPAYLIM` unit tests | 42 | 85 |
| coupled cage | 40 | 122 |
| **sequential cage** | **42** | **127** |

- The isolated cage does much better here than on CTRRULE (9%) and GLDERIVE (24%). PAYLIMIT has no early gate that random input fails (only amount > 0 and a valid pay type), which is consistent with the diagnosis that the isolated cage's weakness comes from gates and input realism, not from any one module.
- The coupled cage's two misses are `027` and `040`, which delete `SET LIM-IDX TO 1` and `SET SEG-IDX TO 1`. Both change payments, the GL and every master file at EOD. The sequential cage catches them using only the translator's native run-unit state (`INDEXED BY` persistence and serial `SEARCH` start), with no bench patch.
- The 11 mutants that survive both isolated and sequential cages change no EOD output and pass the unit tests. 9 are exact-boundary changes (`>` to `>=` on a limit comparison, a threshold constant moved by 0.01, the 30-day new-account window moved to 31); the other 2 delete an assignment whose effect no judge observes. Neither recorded traffic nor reference values produce an amount exactly equal to a limit. The next contract to add is boundary values derived from the program's own constants and the limits it computes.

Across three modules (413 mutants, 234 changing EOD output): isolated cage 68 (29%), unit tests 188 (80%), sequential cage 234 (100%).

### Boundary contract from comparison-operand feedback

Exact-boundary mutants survive because neither recorded traffic nor reference values put an amount exactly on a limit, and many limits are computed (per-type limit × segment multiplier, used-today plus amount). Rather than guess boundaries from the source, the boundary contract asks the oracle:

- Generated numeric comparisons now go through `CobolRuntime.cmp(a, b)` (`src/java.rs`): relational conditions, `EVALUATE` subject/`WHEN` equality, and numeric 88-level and `THRU` ranges. It is `a.compareTo(b)` unless a harness sets `CobolRuntime.CMPLOG`, in which case both operands are recorded.
- `patch-boundary-contract.pl` (`BOUNDARY_CONTRACT=1`): in half the runs, the harness executes the oracle once on the prepared input with logging on, then sets one numeric linkage field to a logged operand, exactly or one unit either side at that field's scale. This is the comparison-operand feedback ("cmplog") technique from coverage-guided fuzzing, applied to an equivalence cage.

PAYLIMIT with recorded + domain + boundary contracts (`results/2026-12-09-paylimit-boundary/`):

| judge | EOD-changing caught (of 42) | all mutants caught (of 145) |
|---|---:|---:|
| coupled cage | 40 | 137 (was 122) |
| **sequential cage** | **42** | **142** (was 127) |

15 verdicts flipped from pass to kill and none the other way; compile, unit-test and EOD columns are identical to the run without the boundary contract. The three survivors:

- `020` deletes `MOVE 00 TO PLM-RETURN-CODE` on the approve path, where the return code is already zero from initialisation. Equivalent; no input distinguishes it.
- `001` moves the new-account window from 30 to 31 days. The boundary is on account age, computed by `DATEUTIL` from two input dates; reaching it needs an open date exactly 30 days before the business date.
- `082` changes `PLM-TXN-LIMIT > WS-NEW-ACCT-ACH-LIMIT` to `>=`. Both sides are computed; no single input field maps onto the boundary.

Both real survivors need a boundary that is a function of several inputs, which single-field operand feedback cannot reach. That is the current edge.

The `cmp` hook required updating one text-shape assertion in `tests/java_translate.rs` (it looked for `)).compareTo(` in generated code); all 43 tests pass and `verify-java` still passes on CardDemo 44/44 and GenApp 31/31.

### One automatic configuration for all three modules

CTRRULE was the last module with hand-picked contracts (a hand-written `DATEUTIL` stand-in, valid business dates, and 1–4 cash items drawn from a list of real amounts). `modules/CTRRULE-generic.conf` (`CONF=CTRRULE-generic MODULE=CTRRULE`) replaces all of that with the same building blocks PAYLIMIT uses: `DATEUTIL` coupled through its own Stage-0 translation; the 2,624-byte input prefix (header plus the 100-entry cash item table) recorded in hex at 8 real `CTRSCAN` calls; reference data from `customers.psv` and the `CUSTREC`/`TRANREC` 88-levels; and the boundary contract.

The first run exposed a defect in the recorded contract: it copied only the first occurrence of fields inside an `OCCURS` group, so items 2–100 kept fuzzed bytes (invisible on GLDERIVE and PAYLIMIT, which have no tables in their linkage). The contract now fills every occurrence, each from the base block or from any occurrence of another recorded block, and nudges recorded scalar DISPLAY/COMP-3 numbers by −1..+3 units with 15% probability so counts, dates and amounts reach their neighbours.

CTRRULE (`results/2026-12-09-ctrrule-generic/`), compile, unit-test and EOD columns identical to the hand-tuned run:

| configuration | sequential cage, EOD-changing (of 114) | sequential cage, all (of 159) |
|---|---:|---:|
| hand-tuned contracts | 114 | 142 |
| **generic, automatic** | **114** | **152** |

The generic configuration catches 14 mutants the hand-tuned one missed (invalid debit/credit codes, an item count of 101, exact thresholds) and misses 4 it caught (`114`, `117`, `119`, `120`). Those 4 need one call in which cash in and cash out each exceed $10,000; the generic contract reaches that combination within 10,000 runs but not within the 2,000-run budget used throughout this benchmark (with the final configuration, run 6,860; `results/2026-12-09-ctrrule-generic/budget-10000.tsv`). The other 3 sequential-cage survivors are equivalent: `061` and `079` change `WS-FOUND = 'Y'` to `> 'Y'` in a loop exit, which can never be true and only lets the search loop run to its normal bound with the same result; `155` sets an exempt status that is already `N`.

PAYLIMIT re-run with the revised recorded contract and recorded + domain + boundary as its default: identical to the committed boundary run on every row (142 of 145; 42 of 42 EOD-changing). GLDERIVE's linkage prefix has no numeric fields or tables, so the revision does not change its inputs.

**Result across three structurally different modules, all with the automatic configuration** (413 mutants, 234 changing EOD output):

| judge | EOD-changing caught (of 234) | all mutants caught (of 413) |
|---|---:|---:|
| isolated `verify-java` cage | 68 (29%) | 157 (38%) |
| the bank's unit tests | 188 (80%) | 252 (61%) |
| **sequential cage, automatic contracts** | **234 (100%)** | **403 (98%)** |

The 10 sequential-cage survivors are 4 equivalent mutants (`CTRRULE 061, 079, 155`, `PAYLIMIT 020`), 4 that need more than the 2,000-run budget (`CTRRULE 114–120`), and 2 whose boundary is a function of several inputs (`PAYLIMIT 001`, age from two dates; `PAYLIMIT 082`, computed limit against a cap).

### Multi-input boundaries: branch-distance search

Correction to the survivor list above: `PAYLIMIT 082` is equivalent, not a multi-input boundary. It changes `IF PLM-TXN-LIMIT > WS-NEW-ACCT-ACH-LIMIT MOVE WS-NEW-ACCT-ACH-LIMIT TO PLM-TXN-LIMIT` to `>=`; when the two are equal the mutant moves 2,500 into a field that already holds 2,500, so no input distinguishes them. That leaves `PAYLIMIT 001` as the one genuine multi-input boundary: the account age is computed by `DATEUTIL` from two input dates and must equal exactly 30.

Search-based test generation handles this with branch distance:

- Each emitted numeric comparison now carries a site id (`CobolRuntime.cmp(site, a, b)`, `src/java.rs`), and `CobolRuntime.CMPSITES` records it alongside the operands.
- `patch-search-contract.pl` (`SEARCH_CONTRACT=1`): in 5% of runs, probe the oracle, pick one comparison site it reached, and hill-climb on the scalar numeric linkage fields (steps of ±1, 10, … 100,000 units, at most 200 oracle runs) to drive |a − b| at that site to zero. A step that leaves the site unreached (an invalid date makes `DATEUTIL` fail, so the age comparison is skipped) counts as no improvement.

A first version searched in 25% of runs with up to 400 evaluations; mutants that survive then cost up to 800,000 oracle runs in the sequential cage, and the sweep was stopped and re-run with the lower budget.

Results with recorded + domain + boundary + search contracts (`results/2026-12-09-paylimit-search/`; compile, unit-test and EOD columns identical to the previous runs):

- PAYLIMIT: exactly one verdict changes: `001` is now caught (the search finds an open date exactly 30 days before the business date). 143 of 145; the survivors are the two equivalent mutants `020` and `082`.
- CTRRULE (generic configuration): unchanged at 152 of 159. The four budget survivors `114`–`120` need cash in and cash out each above $10,000 in one call. That is a compound condition to satisfy rather than an equality to reach, over item amounts inside the `OCCURS` table, which the search does not step.

**Three modules, automatic configuration, sequential cage:** 234 of 234 EOD-changing mutants, 404 of 413 overall. Of the 9 survivors, 5 are equivalent (`CTRRULE 061, 079, 155`, `PAYLIMIT 020, 082`) and 4 are the CTRRULE compound-condition cases, which the same contracts reach at run 6,860 (`results/2026-12-09-ctrrule-generic/budget-10000.tsv`). Every non-equivalent mutant is caught within 10,000 runs; 404 of the 408 non-equivalent mutants (99.0%) within the 2,000-run budget.

Next: condition-satisfying search over repeated-table fields (an objective that makes a compound condition true, not just an operand equal), which would bring the four remaining mutants inside the standard budget.

### Review fixes (2026-12-09)

An external review of PRs #1 and #2 found bugs in both the translator and the harness, and count errors in this document. Each claim was checked before anything was changed.

Harness:

- **Sequence mode wiped Java instance state.** `patch-sequence.pl` created a new `Stage0Program` and `CandidateProgram` for every call. Every candidate judged so far was a translated Stage-0 program that keeps all state in the context, so no verdict depended on it, but a hand-written candidate that keeps state in a Java field would have had it reset for free, and the sequential cage would miss exactly the cross-call bug it exists to catch. Each sequence now uses one oracle instance, one candidate instance and one `HostEnv` per side. `field-state-check.sh` demonstrates it on PAYLIMIT: a candidate whose Java field corrupts output from the second call on passed 2,000 of 2,000 runs with the previous patch and is now caught at the second call; a candidate whose field is harmless passes (`results/2026-12-09-paylimit-search/field-state-check.tsv`).
- **Boundary and search probes ignored run-unit state.** On calls 2..K of a sequence they probed the oracle from empty storage. They now start from a copy of the oracle's current run-unit state (`probeContext`).
- **Sign-separate fields.** The recorded and search contracts, and the generated harness's own fuzz writer, read and wrote `SIGN LEADING/TRAILING SEPARATE` fields as embedded-sign numbers; they now use the field's sign mode.

Translator (also in PR #1): LOCAL-STORAGE had become persistent along with WORKING-STORAGE and is now initialised on every call; `NUMVAL` and `NUMVAL-C` used a numeric read that lost `CR`/`DB` and trailing signs and stopped at spaces, and now follow GnuCOBOL (identical on 20,000 random strings); the step budget flagged a call that finished in exactly `maxSteps` steps and the flag stuck across reused contexts. Each has a regression test that fails on the previous commit.

All three modules were re-run with the corrected harness and translator. The regenerated `results.tsv` files are byte-identical to the committed ones, so every number above stands.

Corrections to this document: the GLDERIVE domain run's isolated cage caught 35 mutants overall and the unit tests 65 (31 and 66 were stated), which makes the three-module totals 157 and 252 (153 and 253 were stated); CTRRULE's EOD-changing mutants change `ctrfile.dat` in 92 of 114 cases, not all, and the 6 crashing mutants change 41 sections, not 36; the "run 7,876" figure had no committed artifact and is replaced by the measured `budget-10000.tsv`; and paragraphs written while `persist-storage.pl` existed now say it was later removed.

Not changed, and why: `CobolRuntime.CMPLOG` is a static, unsynchronised list, which is safe because the harness runs single-threaded and only one oracle probe logs at a time; comparison site ids share the generator's temporary-name counter, so they are unique but not contiguous, which is all the search needs.

Open points from the review: the compositional contracts lived in Perl patches rather than in `legible verify-java` itself, so `--black-box` did not get them (addressed below, "Contracts native to verify-java"); module configs relied on hand-counted byte offsets (addressed below); and no real model-written Java candidate had been run through the sequential cage or swapped into the live EOD pipeline (addressed below, "Real agent-written Java in the live EOD").

### Contracts configured by field name

The review's point that the "automatic" configuration still relied on hand-counted byte offsets (`0:8`, `36`, `62`, …), seed-file column numbers (`cut -d'|' -f26`) and a hand-computed record length (`RECORD_LEN=2624`) was correct. Those are now derived:

- `manifest.json` lists each data item's 88-level values (`condition_values`, both ends of a `THRU` range; `src/java.rs`, test `manifest_lists_88_level_condition_values`), alongside the offsets, lengths, PICs and `OCCURS` strides it already carried.
- `derive-domain.pl` resolves a spec written by data name (`modules/PAYLIMIT.domain`, `GLDERIVE.domain`, `CTRRULE-generic.domain`) against the manifest. Sources are the field's own 88-levels, another copybook's 88-levels, seed-file columns by header name, copybook `VALUE` tables, or literals; `FIELD(1-4)` repeats a group over table occurrences; field widths, padding and offsets come from the layout. The recorded prefix is `RECORD_THROUGH=<field>` instead of a byte count.
- The module configs contain no byte offsets or column numbers.

Equivalence with the hand-written versions: the derived domains for all three modules are identical to the committed `domain.txt` files (5, 5 and 8 field groups); running `setup.sh` with the by-name configs reproduces the committed `recorded.txt` for PAYLIMIT and CTRRULE byte for byte and, for GLDERIVE, the same 170 calls in the same order (the committed file predates hex recording and stores text); and re-judged rows (control plus two or three mutants per module) match the committed results.

What still needs a person: choosing which reference source supplies a field (for example that `PLM-SEGMENT` comes from the `SEGMENT` column of `customers.psv`), the business dates, and explicit invalid values where the defaults (`auto`: a value outside the domain) are not wanted.

### Contracts native to verify-java (2026-12-11)

The contracts were Perl patches applied to a generated `EquivalenceHarness.java`, so they reached only this bench. In particular, a `--black-box` project, whose harness is compiled into `oracle.jar`, could not get them. They are now part of the generated harness and are switched on by `legible verify-java` options, all off by default:

- `--recorded FILE`
- `--domain FILE`
- `--boundary`
- `--search`
- `--callee DIR`, which couples `CALL 'X'` to the `legible translate` output of X, with one context per callee for the run unit
- `--sequence K`
- `--linkage NAME`

The bench passes these flags (`CONTRACTS=` in `modules/*.conf`), and the five superseded patches are deleted. Only the hand-tuned CTRRULE date and amount patches remain, since they are module-specific by design.

**Equivalence with the patches.** For every mutant of all three modules (416 sources, controls included), the old patched cages (caec60a binary, env-gated patches) and the native ones were run side by side at 2,000 runs, seed 1, coupled and sequential. The full contract set was used:
- GLDERIVE: recorded and domain
- PAYLIMIT and CTRRULE-generic: recorded, domain, boundary and search, with the translated DATEUTIL callee

The first status line was identical for all 416 × 2 runs: same verdict, same index of the first failing run, same call within a sequence (`results/2026-12-11-native-contracts/`). The verdicts also match the committed `results.tsv` files.

A fresh `setup.sh` on PAYLIMIT with the rewritten scripts:
- reproduces the committed `recorded.txt` byte for byte, and `domain.txt` up to comment text
- gives the committed rows for the control and four mutants (including the equivalent 020 and 082 and the EOD-wide 040)
- reproduces `field-state-check.tsv`

**New tests** (`tests/java_translate.rs`). Each one uses a mutant that the stock fuzzer passes at seed 1 and that the contract catches:
- `--boundary` and `--search` reach a limit held only in a `VALUE` clause. The `--boundary` case also passes in `--black-box` mode, through `oracle.jar`.
- `--recorded` and `--domain` supply a key no generated input carries.
- `--sequence` catches a Java-field leak at call 1, and a harmless field passes.
- `--callee`: a caller mutant that is equivalent only if the callee really runs is caught under the mock and passes when coupled.

Malformed contract input fails with `status=error`.

### Real agent-written Java in the live EOD (2026-12-11)

Everything above judges mechanical mutants. The open question from the review was what happens with Java an AI agent actually writes.

**Ground truth: the live end-of-day.** `hybrid/shim.c` is a GnuCOBOL-callable C module with the module's name. On the first call it starts a JVM inside the batch step, so one JVM serves one COBOL run unit. Each `CALL` from the unchanged COBOL callers goes to `LegibleBridge`, which runs the Java on the caller's parameter block. The Java's own `CALL 'DATEUTIL'` returns to the real COBOL through `cob_call`. `hybrid/hybrid.sh` swaps the shim in and runs the full 32-step EOD, which takes about 6 s. Controls (`results/2026-12-11-agent-candidates/hybrid-controls.tsv`):
- **Stage-0 translation of each of the three modules:** 0 changed sections, with the baseline's return code.
- **Stage-0 translation of PAYLIMIT mutant 040:** changes exactly the 31 sections the native COBOL mutant changes.
- **A candidate that throws:** the EOD stops with return code 97, and the shim reports the error.

**Candidates.** SWE-2.1 Medium (Devin), the model and prompt of the earlier black-box benchmark (`prompt-PAYLIMIT.md`), wrote idiomatic Java for each module, two runs per module. Each agent got:
- a black-box workspace: `oracle.jar`, `layout.txt`, the COBOL source and its copybooks
- today's check, built from the pre-contract commit caec60a, so it has neither the contract options nor their code

Each agent iterated until `verify-java --valid-only --standalone-candidate` passed. All six did, in 5–16 verifier calls. Audit:
- runtime files byte-identical to the originals
- no access to the repo or to other runs
- no network
- no inspection of `oracle.jar`

**A first attempt that was set aside.** The first attempt gave the agents the current binary. Both agents that finished read `verify-java --help`; one also ran `strings` on the binary to read the contract code, and they iterated with `--boundary --search --sequence`. Those two candidates are kept as a separate condition (`flags-rep1`), not counted as today's workflow.

**Result** (`judged.tsv`). Seed 1, 2,000 runs, `--standalone-candidate`:

| Candidate | Graded check (isolated, valid only) | Isolated (stock fuzzer) | Coupled | Sequential | Live EOD |
|---|---|---|---|---|---|
| PAYLIMIT stock rep 1 | pass | fail (run 158) | pass | pass | 0 sections changed |
| PAYLIMIT stock rep 2 | pass | fail (run 158) | pass | pass | 0 |
| CTRRULE stock rep 1 | pass | fail (run 11) | pass | pass | 0 |
| CTRRULE stock rep 2 | pass | pass | pass | pass | 0 |
| GLDERIVE stock rep 1 | pass | pass | pass | pass | 0 |
| GLDERIVE stock rep 2 | pass | pass | pass | pass | 0 |
| PAYLIMIT flags rep 1 | pass | fail (run 158) | pass | pass | 0 |
| CTRRULE flags rep 1 | pass | fail (run 11) | pass | pass | 0 |

The sequential cage was run again on every candidate with seeds 2–6. That's 10,000 more runs per candidate, with 4 calls each, and all passed (`sequential-seeds.tsv`).

**What this shows.**
1. **No compositional gap on these modules.** Every candidate that passed today's graded check is correct in the live EOD. The hypothesis behind the mutant study was that a single-file pass routinely hides cross-call, callee or upstream-input bugs. On these three modules, with this model and two runs each, it did not occur once.
   - The mutants change behaviour where the isolated cage is blind: state across calls, a callee's real answer, inputs the stock fuzzer doesn't produce.
   - The agents wrote stateless code that passes the caller's bytes to DATEUTIL and handles valid inputs correctly.
   - So the mutant miss rate (71% of EOD-changing mutants) measures what the isolated cage can miss, not how often agent-written code falls into it.
2. **No false alarms from the new cage.** It passed all 8 candidates the EOD accepts. That's 16 judgements at seed 1 plus 40 further sequential seeds. It's evidence that the recorded, domain, boundary and search contracts stay inside what the real pipeline does, as intended.
3. **The isolated cage's failures were false alarms here.** Its 4 failures on agent code (PAYLIMIT ×3, CTRRULE ×2 incl. flags) all come from invalid data that the EOD never supplies. In PAYLIMIT the input date field holds raw `0xFF` bytes: COBOL's `MOVE` to the numeric DATEUTIL field normalises them, while the Java copies them through.

**Correction (2026-12-12): all three PAYLIMIT candidates contain a real business-logic bug that every check above missed.** Point 1 ("every candidate that passed ... is correct") is wrong for PAYLIMIT. PAYLIMIT restricts a new account's ACH payments to $2,500 a day *unless the customer is corporate* (`IF PLM-NEW-ACCT-FLAG = 'Y' AND WS-GROUP = 'A' AND NOT WS-IS-CORPORATE`, lines 241–247). All three committed PAYLIMIT candidates drop the `NOT WS-IS-CORPORATE` guard (`stock-rep1` line 217, `stock-rep2` lines 139 and 159, `flags-rep1` lines 197 and 236). A targeted probe against native GnuCOBOL `PAYLIMIT` + `DATEUTIL` covered 18 valid ACH payments: segments CB/IN/RT, account age 10 or 31 days, $2,500 / $2,501 / $3,000, account limit $10,000. The results are in `results/2026-12-11-agent-candidates/paylimit-native-probe.csv`:

| Version (both stock runs) | Exact 161-byte match with native COBOL | Wrong decisions |
|---|---|---|
| First version that passed the graded check (reconstructed from the agent transcripts) | 18 / 18 | 0 |
| Final committed candidate | 12 / 18 | 4 |
| Final candidate with only the corporate guard restored | 18 / 18 | 0 |

- **The four wrong decisions:** in each, a 10-day-old corporate (CB) or institutional (IN) account sends $2,501 or $3,000. Native COBOL approves (`AOKAY`); the final Java declines with `LNEW` ("new account ACH limit exceeded"). Two further cases get the right decision but the wrong daily or transaction limit bytes.
- **The guard was there, then removed:** both stock agents had it in their first passing version and deleted it during later verifier-driven repairs. Roughly half of each session's tokens were spent after that first pass. The repairs made the code worse.
- **Every check missed it:** the graded check, the isolated, coupled and sequential cages (including seeds 2–6), and the live EOD all passed these candidates. None of their inputs contained a new corporate or institutional account sending more than $2,500 by ACH.
- **This is the first confirmed agent bug in this study.** The compositional contracts did not reach it. Doing so needs a combination of related fields (segment, account age, amount near the limit) that neither the recorded day nor the generators produced.
- **Update (2026-12-12): the oracle had the same bug, and the agents copied it.** `hybrid/replay.sh` on the same 18 payments against native GnuCOBOL (`fixtures/PAYLIMIT-new-account-ach.cases`) gives:
  - Stage-0 as the agents saw it: **12 / 18**, wrong on exactly the six cases where the final candidates are wrong.
  - The three final candidates: 12 / 18 each.
  - Stage-0 after `21657a5`: 18 / 18.

  The translator expanded `... AND WS-GROUP = 'A' AND NOT WS-IS-CORPORATE` as an abbreviated relation, giving `WS-GROUP NOT = "WS-IS-CORPORATE"`: a comparison with the name's spelling, so always true. This is **common-mode failure**: candidate and oracle agree, so every cage passes. It is also **oracle-induced regression**: the agents' first passing versions applied the exception, and a later check on another seed, against a wrong oracle, steered them to delete it.
  - **Same bug elsewhere:** re-translating the corpus changes 46 of 546 programs, including `INTACCR` (`BAL > 0 AND NOT ACCT-CLOSED AND NOT ACCT-ESCHEATED AND NOT ACCT-CHARGED-OFF`), `LNACCR`, `POSTTRAN`, `PAYPROC` and `RATETIER`.
  - **Revised account:** the Java defect is real, but it came from the reference, not from the agents' reading of the COBOL.
  - **Recorded in the repo:** `fixtures/` now holds both cases (this one and the AMLRULES grey-list case). `hybrid/agent.sh` now archives every version of the candidate, so future sessions are not reconstructed from transcripts (PLAN.md step 1).
- **Caveats:**
  - The 18 cases were built after inspecting the suspect code. It is a targeted counterexample, not a blind accuracy measure.
  - The intermediate versions were reconstructed from transcripts that are not committed (they contain local paths).

**Limits.**
- Three small modules (215–322 lines), one model, two runs each, and one business day as ground truth.
- The modules are leaf-like: one callee, no files, no state kept across calls by design. The compositional failure modes need code where an agent has to get cross-call state, a callee's side effects or a multi-record protocol right. CTRSCAN, PAYPROC and the GL reconciliation chain are the next candidates.
- The live-EOD bridge (`hybrid/`) is what makes that test cheap: about 6 s per candidate, with the batch unchanged.

### Preregistered zero-config blind holdout on unseen EOD days (`2026-12-11-blind-holdout`)

Because `CTRRULE`, `GLDERIVE` and `PAYLIMIT` were iteratively inspected while designing `--sequence`, `--domain`, `--boundary` and `--search` — and `--recorded` previously captured inputs on the exact same `2026-09-30` EOD day used for grading — we locked a strict anti-overfitting holdout (`bench/compositional/PREREGISTRATION_HOLDOUT.md`, frozen at `30714c4`, with process-group timeout guard `c58a2ad`):

1. **Zero per-module human configuration (`CONF=AUTO`):** No `.conf` or `.domain` file exists for any holdout module. `LINKAGE`, `RECORD_LEN`, unit-test driver `UT*`, static `--callee` translations, and `auto-domain.pl` reference groups are derived mechanically. During Phase-1 construction of `auto-domain.pl` and `perturb-inputs.pl`, all 17 untouched EOD rule modules were blocked by Devin sandbox `permissions.deny` (`0` holdout file references verified in the build ATIF transcript).
2. **Train Day != Test Days (`EOD_MODE=unseen`):** `--recorded` captures linkage traffic strictly on Seed Day 1 (`2026-09-30`). Ground-truth EOD evaluation runs on **two unseen EOD scenarios** (`124` logical snapshot sections total) with deterministically perturbed transaction, payment, and ACH feeds (`perturb-inputs.pl`, seed `99999`): `day2.*` (second consecutive business day `2026-10-01` after clean Day-1 baseline state advance) and `ye.*` (year-end cycle `2026-12-31`, activating month-end `16x` and year-end `17` steps).
3. **Zero outer-timeout fabrications:** Every `UT`, `verify-java` cage, and EOD scenario is bounded individually by `run-bounded.pl` / `--timeout-ms`; `0` rows across all `1,654` valid mutants hit the outer runner fallback, so every `cage_isolated`, `cage_coupled`, and `cage_sequential` cell reflects an actual 2,000-run cage execution. (For instance, on `AMLRULES`'s 7 infinite-loop COBOL mutants `139, 140, 173, 178, 179, 181, 182`, `cage_isolated` genuinely ran and returned `pass` on all 7 because random inputs never reached the loop, whereas `cage_coupled` and `cage_sequential` reached the loop and returned `KILL` via `stepBudgetExhausted` on all 7.)

#### Endpoint A — Mutant sensitivity: Blind Holdout (6 untouched modules) vs. Dev Set (3 modules) under identical `CONF=AUTO EOD_MODE=unseen`

| Set & Module | Day-1 Recorded Calls | Auto Domain Groups | Valid Mutants | Unseen-EOD-Changing | Isolated (`EOD / All`) | Unit Tests (`EOD / All`) | Coupled (`EOD / All`) | **Sequential (`EOD / All`)** | Unseen-EOD Survivors |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| **Blind Holdout: `AMLRULES`** (540L) | 20 | 0 | 361 | 270 | `7 / 18` | `225 / 273` | `264 / 336` | **`267 / 346`** | `086, 103, 287` |
| **Blind Holdout: `TRANVAL`** (431L) | 97 | 3 | 254 | 110 | `27 / 48` | `107 / 200` | `107 / 177` | **`110 / 187`** | none |
| **Blind Holdout: `STRCRULE`** (352L) | 8 | 0 | 229 | 154 | `7 / 18` | `139 / 179` | `149 / 203` | **`154 / 212`** | none |
| **Blind Holdout: `CUTOFF`** (297L) | 12 | 2 | 136 | 60 | `31 / 77` | `59 / 86` | `56 / 121` | **`60 / 129`** | none |
| **Blind Holdout: `DELQBKT`** (284L) | 14 | 2 | 146 | 94 | `1 / 9` | `72 / 92` | `90 / 117` | **`93 / 126`** | `043` |
| **Blind Holdout: `AMORTCLC`** (283L) | 0 | 5 | 115 | 0 | `0 / 21` | `0 / 82` | `0 / 100` | **`0 / 103`** | none *(LNBILL inactive)* |
| **BLIND HOLDOUT TOTAL (6 modules)** | — | — | **1,241** | **688** | **`73 / 688` (`10.6%`)** *(all: `191` = `15.4%`)* | **`602 / 688` (`87.5%`)** *(all: `912` = `73.5%`)* | **`666 / 688` (`96.8%`)** *(all: `1,054` = `84.9%`)* | **`684 / 688` (`99.4%`)** *(all: `1,103` = `88.9%`)* | **4** (`99.4%` killed) |
| **Dev Comparison (`CTRRULE`, `GLDERIVE`, `PAYLIMIT`)** | — | — | **413** | **235** | **`77 / 235` (`32.8%`)** *(all: `157` = `38.0%`)* | **`194 / 235` (`82.6%`)** *(all: `252` = `61.0%`)* | **`232 / 235` (`98.7%`)** *(all: `369` = `89.3%`)* | **`235 / 235` (`100.0%`)** *(all: `374` = `90.6%`)* | **0** (`100.0%` killed) |

All 9 unmutated controls (`000`) passed every cage and produced `none` changed sections across all 124 unseen EOD sections. Notice how little generalization drop occurred from Dev (`100.0%` EOD-changing, `90.6%` all) to the zero-touch Blind Holdout (**`99.4%` = `684 / 688` EOD-changing**, `88.9%` all — compared with **`10.6%`** for the stock isolated cage and **`87.5%`** for the bank's unit tests), and even on `AMORTCLC` where `recorded = 0` calls occurred on Day 1, `auto-domain.pl` + `--boundary` + `--search` + `DATEUTIL` coupling still killed `103 / 115` (`89.6%`) mutants versus `21 / 115` (`18.3%`) isolated.

**Correction after the run (Stage-0 oracle bug, fixed in `f50eb72`).** The table above is the run as preregistered, with the oracle as frozen. It was produced with a Stage-0 translator that turned subscripted level-88 conditions into a constant `false` (`IF HRC-GREY-LIST(HRC-IDX)` became `(BigDecimal.ZERO).signum() != 0`, with nothing reported). In `AMLRULES` this meant the oracle never applied the FATF grey-list downgrade (`'M'` instead of the scenario's `'H'`). Because both the original and each mutant went through the same broken translation, the mutant comparison is unaffected except where a mutant touches that branch. Those are mutants `102` and `103` (lines 220–222). Re-judged with the fixed translator (`AMLRULES/rejudged-after-f50eb72.tsv`; agent re-judge in `agent-judged-after-f50eb72.tsv`):
- `102` is unchanged (still killed).
- `103`, which deletes `MOVE 'M' TO WS-HIT-SEVERITY`, was a survivor only because the oracle could not see the line. It is now killed by both the coupled and sequential cages.

Corrected figures:
- `AMLRULES`: coupled `265 / 337`, sequential **`268 / 347`**, survivors `086, 287`.
- Holdout total: coupled `667 / 688` (`96.9%`), sequential **`685 / 688` (`99.6%`)**, `3` survivors.
- The isolated and unit-test columns do not change.

#### Endpoint B — Blind `swe-2-1-medium` clean-room Java translations in live unseen-day EOD (`agent-judged.tsv`)

Each of the 6 holdout modules was translated once by `swe-2-1-medium` in an isolated `--black-box` workspace using the pre-contract `caec60a` verifier (`verify-java --valid-only --standalone-candidate`), then judged across all four 2,000-run cages and swapped via `hybrid/shim.c` into the live `EOD_MODE=unseen` (`Day 2 + Year-End + perturbed inputs`) batch pipeline:

| Holdout Module | Graded (`--valid-only` isolated) | Isolated (stock fuzzer) | Coupled (`CONF=AUTO`) | Sequential (`CONF=AUTO --sequence 4`) | Live Unseen EOD (`124` sections) |
|---|---|---|---|---|---|
| `AMLRULES-rep1` (540L) | pass (`2000`) | pass (`2000`) | ~~mismatch (`run=237`)~~ pass (`2000`) after `f50eb72`; the mismatch was an oracle bug | ~~mismatch (`run=32 call=2`)~~ pass (`2000`) after `f50eb72` | `0` changed (`rc=4`, `shim=0`) |
| `TRANVAL-rep1` (431L) | pass (`2000`) | pass (`2000`) | pass (`2000`) | pass (`2000`) | `0` changed (`rc=4`, `shim=0`) |
| `STRCRULE-rep1` (352L) | pass (`2000`) | pass (`2000`) | pass (`2000`) | pass (`2000`) | `0` changed (`rc=4`, `shim=0`) |
| `CUTOFF-rep1` (297L) | pass (`2000`) | pass (`2000`) | pass (`2000`) | pass (`2000`) | `0` changed (`rc=4`, `shim=0`) |
| `DELQBKT-rep1` (284L) | pass (`2000`) | pass (`2000`) | pass (`2000`) | pass (`2000`) | `0` changed (`rc=4`, `shim=0`) |
| `AMORTCLC-rep1` (283L) | pass (`2000`) | pass (`2000`) | pass (`2000`) | pass (`2000`) | `0` changed (`rc=4`, `shim=0`) |

**What the blind holdout revealed:**
1. **`6 / 6` live unseen-day EOD passes (`0` changed sections across `day2.*` and `ye.*`).**
2. **The `AMLRULES-rep1` mismatch was a bug in the oracle, not in the agent's Java (corrected 2026-12-11).** As run, both `CONF=AUTO` compositional cages reported a mismatch (`coupled` at `run=237`, `sequential` at `run=32 call=2`). The agent wrote alert severity `'M'` where the oracle wrote `'H'`, at byte offset `14912`, for a `WWIR` wire to Nigeria (`LIST G`). We first reported this as a real agent bug. Running the real GnuCOBOL `AMLRULES` on the counterexample input gives output identical to the agent's Java, byte for byte: grey-list countries are downgraded to `'M'`, as the COBOL says (`IF HRC-GREY-LIST(HRC-IDX) MOVE 'M' ...`).
   - **Cause:** the Stage-0 translator mistranslated the subscripted level-88 condition as constant `false`, without reporting it.
   - **Scope across the corpus:** `7` sites in `3 / 546` programs (`AMLRULES`, `RATETIER`, `RATEINQ`). `RATETIER` selects interest-rate tiers for `INTACCR`.
   - **Fix (`f50eb72`):** subscripted and qualified condition names are now translated, and any unresolvable condition is reported as unhandled. Only those 3 translations change.
   - **After the fix:** `AMLRULES-rep1` passes all four cages.

   So no holdout candidate failed any cage or the live EOD after the fix. That does not make them proven correct: the Dev-set PAYLIMIT candidates also passed everything, yet drop a corporate exception that native COBOL applies. See the correction under "Real agent-written Java in the live EOD". The compositional cage did not catch an agent bug here. It exposed a silent defect in the reference it compares against, which no isolated cage could reach. The general lesson is that a disagreement between a candidate and the oracle must be checked against the real COBOL before it is attributed to the candidate.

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

## Historical backlog: structural extraction

These are follow-ups from the extraction study. The [current migration plan](PLAN.md) prioritizes cost, independent behavioral checks and Java maintainability.

Completed in v1: selective `--select` queries, compact query-specific file tables, the agent usage skill, deterministic `legible/1` output, and bounded EUC-JP/Shift-JIS decoding.

Candidates from that study:

- Design benchmark v3 from the completed large-program screen: remove nested-schema ambiguity, use tasks that separate structural correctness from formatting compliance, measure cache-sensitive cost more directly, and test whether a more opinionated Legible skill can reduce redundant raw-source verification without increasing hallucination.
- Complete the target-level oracle audit for one nasty file: manually verify every extracted edge target and diagnostic in `ORCGM01.CBL`.
- Parse ORCA build metadata enough to generate or ingest `MCPAREA` provenance as explicit evidence.
- Add explicit `--encoding` configuration for cases heuristic detection cannot settle, especially EBCDIC/CP930-family input.
- Add simple deterministic constant propagation for direct `MOVE literal TO variable; CALL variable` chains.
- Improve COPY REPLACING from text substitution to token-aware pseudo-text matching.
- Model CALL USING effects and additional flow verbs.
- Add a repository-level index for cross-program static call queries.
- Run X-COBOL breadth corpus and classify failures by deterministic vs environment-dependent causes.
