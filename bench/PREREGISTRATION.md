# Preregistered benchmark: raw COBOL vs Legible context

Date: 2026-12-05
Status: amended before any real model benchmark run; no model results existed when the Devin primary-runner amendment was registered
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

### Pre-run amendment: Devin as primary external-validity runner

No real model benchmark run had been executed when this amendment was registered. The primary registered runner is now Devin CLI because the practical product question is whether Legible helps a real agentic coding environment, not merely a minimal synthetic tool harness.

Registered primary settings:

- provider/runner: Devin CLI `3000.16.16` or newer compatible local CLI
- requested exact model UID: `swe-2-1-medium` (display name SWE-2.1 Medium); the runner validates this string against `devin models list` before execution, and any correction to the exact UID before the first live run must be recorded as a pre-run correction rather than pooled silently
- permission mode: `autonomous`
- OS sandbox: enabled
- process model: `in-process`
- subagents: disabled through `subagents_enabled: false`
- external rules/skills/config imports: disabled where supported (`agents_standard`, Cursor, Windsurf, Claude, Copilot, Codex, Kiro, OpenCode, Zed, and cloud imports)
- maximum wall time per run: `1200` seconds
- replicates per program/condition: `3`
- fixed replicate-major interleaving of runs to reduce time-drift confounding

Each Devin run executes in a fresh temporary workspace copied from the prepared isolated run directory. The original benchmark output tree and the Legible repository are denied through `Read(...)` rules. The runner exports an ATIF transcript, saves stdout/stderr, copies back only `answer.json` and the transcript, and records the requested model, command hash, exit status, wall time, and answer status.

Token accounting uses ATIF `final_metrics.total_prompt_tokens` / `total_completion_tokens` when present; otherwise it sums per-step `metrics.prompt_tokens` / `completion_tokens`. If Devin's export schema does not expose token telemetry for a run, cost is reported as missing rather than inferred from wall time or file bytes.

### Harness-hardening amendment after plumbing pilots

Before the official benchmark run, three non-scoring plumbing pilots were executed on the small `ORCBUPMAIN` fixture solely to validate authentication, sandbox startup, answer-file copying, ATIF export, and scoring plumbing. They are infrastructure/pilot evidence only, are not part of the registered 18-run result set, and must not be pooled with official results.

Those pilots exposed two harness-control gaps. Before official execution, the runner was hardened to:

- configure the sandbox child-process network allowlist to the nonexistent `invalid.invalid` domain, so ordinary shell network access should not be usable without an impossible interactive approval;
- deny the built-in `webfetch` and `web_search` tools and broad HTTP/HTTPS fetch patterns through permission rules;
- automatically scan exported ATIF tool arguments for web-tool use, network shell commands, references to denied repository/benchmark roots, and parent-directory traversal.

Residual limitation: Devin may still inject built-in, account, or plugin skill metadata that is not controlled by the documented `read_config_from` switches. In the pilot this consisted of small unrelated skill descriptions; no benchmark-specific skill or repository rule was injected. Because any such residual Devin harness context is constant across conditions, it is a generalization/measurement limitation rather than a condition confound. It is audited and reported rather than falsely claimed absent.

### Secondary controlled harness

The Anthropic tool-use harness remains implemented as a secondary controlled mechanism benchmark. It exposes only `list_files`, `read_file`, `search_text`, `write_answer`, and `run_legible` in `select`, and records exact Anthropic API usage. Its original registered settings were provider Anthropic, model `claude-sonnet-4-6`, temperature `0`, max output tokens per API step `2048`, and maximum tool-use steps `30`. It is not required for the primary Devin conclusions.

## Scoring

- Scalar fields are exact and type-strict.
- Set-valued fields receive partial credit for correct entries and symmetric penalties for extra entries, clipped to `[0, points]`.
- Missing or malformed answers score zero for the missing fields.
- Infrastructure failures are excluded once and rerun. Repeated infrastructure failures are reported separately.
- Model failure to submit parseable JSON through `write_answer` or `answer.json` scores zero.

Primary accuracy endpoint:

> normalized points per program run, averaged across replicates and then equally across the two programs

Primary cost endpoint:

> sum of input/prompt tokens across all model steps reported by the active registered runner; for Devin this means ATIF prompt-token telemetry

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
- Prompt/input tokens summed across steps are billed-context tokens, not unique bytes read; rereading or resubmitting conversation state is inherent to agentic model use. Devin token accounting depends on exported ATIF telemetry and may be less transparent than direct provider API usage.
- The shell runner is only a portability fallback and does not provide token accounting or strict tool sandboxing. It is not valid for registered conclusions. The Anthropic runner is a secondary controlled harness; the primary registered runner is Devin CLI.
- Devin CLI is a real agent harness with its own prompts, tools, compaction, permissions, and model-serving behavior. Because the harness is held constant across conditions, this does not confound the raw/full/select comparison, but it does bound generalization: the primary claim is about Devin-style agents, not every possible agent harness.
- Devin sandboxing reduces but does not eliminate all possible leakage. The benchmark therefore combines workspace isolation, deny rules, disabled imports/subagents, prompt instructions, exported transcripts, and post-run transcript audit rather than relying on any one control.
- Fixtures copy only copybooks resolved by the target program, not the entire 2,471-file ORCA copy directory. This isolates target-program reasoning but understates repository-scale search noise.
- This benchmark does not measure long-horizon maintenance tasks. It measures structural fact retrieval, unknown handling, and selective context use.

## Amendment rule

Any change to tasks, oracle answers, scoring, prompts, conditions, model settings, or decision thresholds after a real model run starts must be committed as a separate explicit amendment. Results before and after the amendment must not be pooled as if they were one preregistered experiment.
