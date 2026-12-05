# Preregistered benchmark: raw COBOL vs Legible context

Date: 2026-12-05
Status: registered before any real model benchmark run
Machine-readable source of truth: `bench/benchmark.json`

This is a small-sample screening experiment, not a proof of generality.

## Question

When an agent answers objective structural questions about production COBOL, how do three context conditions compare?

1. `raw`: source and copybooks only
2. `full`: source, copybooks, and the complete Legible structural artifact
3. `select`: source, copybooks, the Legible binary, and the selective-query skill

The hypothesis is not merely that Legible improves accuracy. It is that selective retrieval can preserve or improve accuracy while requiring much less model context than raw inspection or full-artifact inspection.

## Fixture programs

- `ORCGM01`: large fixed-format ORCA production program with copybooks, static calls, simple data movement, unreachable code, unresolved build-generated copybook state, and confusable procedure names.
- `ORCBUPMAIN`: small ORCA batch launcher with a dynamic CALL target.

The run directories are isolated. Each contains only the target source, resolved copybooks, condition-specific materials, prompt, and harness metadata. The oracle file remains outside the run directories.

## Tasks

Eight objective tasks, weighted to 23 total points:

- direct PERFORM caller and line
- static external CALL target and line
- conservative reachability plus active/commented evidence
- unresolved copybook status without inventing generated contents
- complete set of literal writes to `MCP-FUNC`
- visually confusable procedure names
- dynamic versus static CALL target
- direct entry-section PERFORM targets

The exact oracle and per-field scoring checks are frozen in `bench/benchmark.json` before real model execution.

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

## Model and harness settings

Registered settings:

- provider: Anthropic
- model: `claude-sonnet-4-6` (a fixed, documented model ID compatible with explicit `temperature: 0` in this harness; changing models is an amendment)
- temperature: `0`
- max output tokens per API step: `2048`
- maximum tool-use steps: `30`
- maximum wall time per run: `1200` seconds
- replicates per program/condition: `3`
- fixed replicate-major interleaving of runs to reduce time-drift confounding

The built-in harness exposes only controlled tools:

- `list_files`
- `read_file`
- `search_text`
- `write_answer`
- `run_legible` only in the `select` condition

This design measures the context actually returned to the model and records Anthropic usage for every API step. The harness also records which files were read or matched, whether the full artifact was opened, which Legible selectors were used, tool-result bytes, API input/output tokens, wall time, and whether a valid answer was submitted.

## Scoring

- Scalar fields are exact and type-strict.
- Set-valued fields receive partial credit for correct entries and symmetric penalties for extra entries, clipped to `[0, points]`.
- Missing or malformed answers score zero for the missing fields.
- Infrastructure failures are excluded once and rerun. Repeated infrastructure failures are reported separately.
- Model failure to submit parseable JSON through `write_answer` scores zero.

Primary accuracy endpoint:

> normalized points per program run, averaged across replicates and then equally across the two programs

Primary cost endpoint:

> sum of Anthropic `input_tokens` across all API steps

Secondary measurements:

- output tokens
- tool-result bytes
- wall time
- files read or matched
- full-artifact use
- Legible selectors used
- parse/answer failures

## Registered decision rule

Strong support for selective retrieval requires both:

1. mean select accuracy at least `0.10` above raw accuracy
2. mean select input tokens no more than `0.70` of raw input tokens

Selective retrieval is preferred to full artifacts when both:

1. select accuracy is no more than `0.05` below full accuracy
2. select input tokens are no more than `0.50` of full input tokens

Otherwise the result is inconclusive or unfavorable. Exact ties neither pass nor fail superiority thresholds.

## Leakage controls

- The oracle is not copied into run directories.
- Prompt construction is tested not to include oracle-only answer strings.
- Run metadata records prompt and config hashes.
- Transcripts record actual tool access rather than inferring use from file presence alone.
- “Not opened” is not treated as proof of non-use if content was otherwise injected; in this harness artifact and source contents are only injected through explicit tool results.
- Conditions are compared using the same model, tasks, replicates, tool harness, and scoring code.

## Known limitations

- Two programs and three replicates can only detect large effects.
- ORCA is public production code, so model pretraining contamination cannot be ruled out. Because conditions use the same model, this mostly affects absolute scores rather than differences.
- Anthropic input tokens summed across steps are billed-context tokens, not unique bytes read; rereading the conversation in each step is inherent to the API.
- The shell runner is only a portability fallback and does not provide token accounting or strict tool sandboxing. Registered conclusions require the Anthropic runner.
- Fixtures copy only copybooks resolved by the target program, not the entire 2,471-file ORCA copy directory. This isolates target-program reasoning but understates repository-scale search noise.
- This benchmark does not measure long-horizon maintenance tasks. It measures structural fact retrieval, unknown handling, and selective context use.

## Amendment rule

Any change to tasks, oracle answers, scoring, prompts, conditions, model settings, or decision thresholds after a real model run starts must be committed as a separate explicit amendment. Results before and after the amendment must not be pooled as if they were one preregistered experiment.
