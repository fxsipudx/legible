# Preregistered benchmark v2: large-program raw COBOL vs Legible context

Date: 2026-12-05
Status: draft prepared before any v2 model run; do not run scoring sessions until this status is explicitly frozen
Machine-readable source of truth: `bench/benchmark_v2.json`

This is a new small-sample screening experiment. It is not a continuation of v1 and must not be pooled with v1 results.

## Why v2 exists

The completed v1 screen (`bench/results/2026-12-05-devin-swe-2-1-medium/`) was mostly at accuracy ceiling: raw scored 0.990196 while full and select scored 1.0. It therefore had little room to detect accuracy differences. It also showed that selective retrieval helped cost mainly on the larger `ORCGM01` fixture and hurt on the small `ORCBUPMAIN` fixture.

V1 exposed a second methodological problem: the full-artifact condition was not “stuff the whole artifact into context.” It was a grep-able artifact in the workspace. A competent agent can search that artifact selectively, so `full` is an active comparator exposing much of the same deterministic information as the query interface. Requiring select to cost half of full was therefore not a well-motivated primary test.

V2 keeps full as a reference comparator but makes the primary claim only about select versus raw.

## Question

For large production COBOL programs with nontrivial control-flow and naming traps, does selective Legible retrieval improve objective structural-answer accuracy while reducing cumulative prompt/input tokens compared with raw source access in a real Devin-style agent harness?

## Fixture programs

All three are large fixed-format ORCA production programs:

- `ORCGKT02` — about 296 KB, 7,063 lines, 249 procedures, 34 statically unreachable procedures, dead-chain references, duplicate paragraph names, and 70 COPY events.
- `ORCGS02` — about 383 KB, 9,479 lines, 429 procedures, near-duplicate `910`/`911` database sections, six dynamic CALL targets, and 93 COPY events.
- `ORCGKT01` — about 432 KB, 10,587 lines, 371 procedures, deep dead-code chains, many GO TO edges, visually confusable procedure names, and duplicate paragraph names.

No small/easy program is included. Therefore results must not be interpreted as evidence about small files, where v1 already showed tool overhead can be counterproductive.

## Task design

Nineteen objective tasks are frozen in `bench/benchmark_v2.json`. They deliberately include stress cases that were rare or absent in v1:

- dead-chain reachability where an active PERFORM occurs inside an unreachable caller
- exact direct PERFORM caller/callee enumeration with line numbers
- near-duplicate `910-DBSELECT-SEC` versus `911-DBSELECT-SEC` discrimination
- complete string-literal writes to `MCP-FUNC`, including unreachable sections
- dynamic versus static CALL handling without inventing runtime targets
- duplicate paragraph declarations in different sections
- a capital-O versus digit-zero procedure-name trap
- unresolved build-generated `MCPAREA` copybook status

Set-valued answers receive partial credit with symmetric penalties for extra entries, as in v1.

## Oracle construction and independent audit

Legible was used to generate candidate facts because it is the system under test, but the frozen oracle was not accepted on Legible's authority alone. `bench/audit_v2_oracle.py` independently audits the exact oracle facts against the raw fixed-format sources:

- validates active/comment status using the fixed-format indicator column
- independently scans direct PERFORM edges, CALL statements, duplicate Area-A paragraph declarations, and single-line literal MOVEs to `MCP-FUNC`
- validates exact source lines and containing sections
- independently reproduces static/dynamic CALL census counts
- proves the closure of each dead-chain reachability trap from textual references
- confirms initial `EXIT PROGRAM` boundaries
- confirms there are no unaudited `PERFORM THRU`, `ALTER`, or fixed-format continuation lines in these fixtures

Run:

```sh
python3 bench/audit_v2_oracle.py
```

This is a targeted oracle audit, not proof that Legible implements full COBOL semantics.

## Conditions

### `raw`

Available:

- `src/`
- `copybooks/`

Not available:

- Legible binary
- Legible artifact
- Legible skill

### `full`

Available:

- `src/`
- `copybooks/`
- complete artifact at `legible/PROGRAM.legible`

### `select`

Available:

- `src/`
- `copybooks/`
- `tools/legible`
- `LEGIBLE_SKILL.md`

Not available:

- pregenerated full artifact

## Harness and model settings

The primary runner is Devin CLI, registered before live v2 execution:

- requested exact model UID: `swe-2-1-medium` (SWE-2.1 Medium)
- permission mode: `autonomous`
- OS sandbox: enabled
- process model: `in-process`
- subagents disabled
- documented external rules/skills/config imports disabled
- fresh temporary isolated workspace per run
- original repository and benchmark output tree denied through read permissions
- built-in web tools denied
- sandbox child-process networking limited to nonexistent `invalid.invalid`
- ATIF transcript export for every run
- automated transcript scan for web use, network shell commands, denied-root references, and parent-directory traversal
- maximum wall time per run: 1800 seconds
- replicates: 3 per program/condition
- total planned scoring sessions: 27

The Anthropic runner remains a secondary controlled harness and is not required for primary conclusions.

## Endpoints

Primary accuracy endpoint:

> normalized points per program run, averaged across replicates and then equally across the three programs

Primary cost endpoint:

> sum of input/prompt tokens across all model steps reported in ATIF telemetry

Prespecified secondary/sensitivity measurements:

- noncached input tokens (`input_tokens - cached_tokens` when available)
- output/completion tokens
- total model steps
- wall time
- artifact opening and Legible invocation evidence
- parse/answer failures
- transcript security audit counters

Input tokens are cumulative prompt tokens across agentic steps, including cached prompt tokens. They measure context burden under this harness, not unique source bytes read. Noncached input tokens are reported separately because cache behavior can be noisy.

## Registered decision rule

Strong support for selective retrieval on large/nasty programs requires both:

1. mean select accuracy at least `0.10` above raw accuracy
2. mean select input tokens no more than `0.70` of raw input tokens

Full artifacts are an active reference comparator but are not part of the strong-support rule. Select-vs-full accuracy and cost are reported as secondary practical evidence without a superiority threshold because grep-ing a full artifact can expose much of the same deterministic information as selectors.

Exact ties neither pass nor fail superiority thresholds. If token telemetry is missing, cost is missing rather than inferred from wall time or bytes.

## Failure handling

- API/transport/harness startup failures are excluded once and rerun.
- Repeated infrastructure failures are reported separately.
- Failure to write parseable `answer.json` scores zero.
- Exhaustion of the registered wall-clock budget in an otherwise successfully running session is a model/harness outcome, not an infrastructure failure.

## Leakage controls

- Oracle remains outside run directories.
- Prompt construction must not include oracle-only answer strings.
- Fixture metadata records prompt/config/source/copybook hashes.
- Original repository and benchmark output tree are denied to the agent.
- Network and web access are denied and audited.
- ATIF transcripts are retained locally for audit.
- “Not opened” is not treated as proof of non-use if content was otherwise injected; artifact/tool use is interpreted only as access-pattern evidence.

## Known limitations

- Three programs and three replicates still form a small screen, not a proof of generality.
- ORCA is public code, so pretraining contamination cannot be ruled out. Holding the model constant across conditions limits but does not eliminate this concern.
- Results generalize at most to Devin-style agents on similar large fixed-format COBOL programs.
- Devin injects its own system/tool context. This is constant across conditions but bounds model-only interpretation.
- Prompt caching and model-service latency can be noisy. Primary cost uses cumulative input tokens as registered, with noncached tokens as a sensitivity measure.
- The tasks measure structural fact retrieval and unknown handling, not long-horizon maintenance or semantic modernization.
- Legible-generated candidate facts were independently line-audited, but the audit script is narrow and does not make the oracle compiler-equivalent.

## Amendment rule

Any change to tasks, oracle answers, scoring, prompts, conditions, model settings, fixtures, or decision thresholds after a real v2 model run starts must be committed as a separate explicit amendment. Results before and after the amendment must not be pooled as if they were one preregistered experiment.
