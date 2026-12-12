# Plan: reduce AI work per accepted Java migration

The [product goal](VISION.md) is Java that engineers can maintain independently. The next experiment asks whether generating typed record accessors saves work **after** accounting for repairs, testing and maintenance. Do not assume byte handling explains the cost of a long agent session.

## 1. Capture a baseline before changing translation

Start with `PAYLIMIT`, `CTRRULE` and `GLDERIVE` as development fixtures. Extend the agent benchmark to save immutable candidates at first compile, first passing development check, every subsequent repair and final submission. Record source and candidate hashes, model, prompt, effective commands, compiler versions, seeds, elapsed time and token counts at each checkpoint.

Replay checkpoints after the session against the same independent cases. Track both newly fixed cases and previously passing cases that broke. Do not feed hidden results back to the agent or use them to select the winning checkpoint. Specify the submission rule before running.

**Exit criterion:** reproduce the [PAYLIMIT regression](bench/compositional/results/2026-12-11-agent-candidates/paylimit-native-probe.csv) from archived checkpoints without reconstructing code from a conversation. Keep the AMLRULES simulator error as a separate regression fixture. Neither is new holdout evidence.

## 2. Measure typed record generation

Generate named Java accessors from layout metadata. Keep physical storage in adapters; exercise signed decimals, scale, padding, group moves, overlapping views and table bounds against native fixtures. Give the agent the generated API instead of asking it to hand-code offsets.

Compare three workflows on the same programs:

| Workflow | What the agent receives |
| --- | --- |
| Raw AI | COBOL, copybooks, normal tools and native smoke tests |
| Current Legible | Same baseline plus the existing black-box workflow |
| Typed Legible | Current workflow plus generated record accessors |

Hold model, tool permissions, development test access, retry limits and time budgets constant apart from the named intervention. Include setup and generation costs. Measure time and tokens before and after the first pass separately.

**Decision:** keep typed accessors if they improve cost, time or maintenance without degrading independent behavior. If repair dominates, investigate which edits caused regressions before building more generators. Report a negative result if the extra layer does not help.

## 3. Protect supported logic and narrow AI edits

Generate structured Java for a small, explicit subset: assignments, predicates, bounded conditionals and fixed-scale calculations with known semantics. Preserve the order of effects and reject unsafe rewrites involving aliasing, fallthrough or hidden state. Record which source regions are generated, AI-written or unresolved.

Start with one checked refactoring: extract a side-effect-free predicate into a named method. The model proposes the name and boundary; the compiler checks dependencies and moves the expression intact. For code outside the supported subset, supply a bounded Java task with its state and external effects. Test the assembled application, not just individual methods.

**Decision:** compare against the typed workflow at equal budgets. Continue only if narrower edits reduce work or repair regressions without shifting complexity into opaque helpers. Defer parallel agents and whole-batch decomposition until this comparison is informative.

## 4. Evaluate on fresh software

All nine previously graded banking modules are now development data, including the original six holdouts. Preserve those studies as historical results. Select fresh programs mechanically, preferably from an unseen application. Freeze code, prompts, budgets, scoring, maintenance tasks and exclusions in a new preregistration before opening the holdout.

- **Behavior:** compare to original execution or independent recorded evidence on hidden cases, including related fields, boundary combinations, repeated calls and system outputs. Report simulator-only matches separately. Distinguish mismatch, timeout, error, unsupported and not-run. Bound every execution as required by [AGENTS.md](AGENTS.md).
- **Maintainability:** have a Java engineer blind to the workflow build the project and implement a specified rule change without COBOL, Legible or AI. Measure time, correctness and unintended regressions. Review the complete delivered code, including adapters and runtime dependencies.
- **Cost and latency:** divide total spend across all attempts, including failures, by the number accepted. Report acceptance rate, end-to-end time, human effort, compute and fresh, cached and output tokens separately. If pricing is unavailable, report usage rather than claiming dollar savings.
- **Generalization:** repeat runs, compare paired outcomes by program, and check the result with a stronger model. Do not treat thousands of inputs from one program as thousands of independent migrations.

An accepted migration must pass the predefined behavior and maintenance checks without undisclosed fallbacks. Claim a cheaper, faster migration only if both cost and elapsed time improve over the strong baseline without sacrificing acceptance or maintainability. Claim better fidelity only if independent evidence shows fewer defects.
