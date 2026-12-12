# Legible: COBOL to Java that a Java team can own

**Goal:** deliver maintainable Java faster and at lower total cost than a capable AI agent working directly from COBOL, without sacrificing behavior. This is the hypothesis we need to test, not a claim about today's CLI.

The research question is **how little code does an AI need to write to achieve that result?** Let the compiler handle supported operations, use AI for design and difficult rewrites, and check the assembled application against independent evidence.

## What ships

The deliverable is an ordinary Java project with source, build instructions, regression tests and a record of what was checked. A Java team should be able to build it, change a business rule and run its tests without Legible or an AI service.

- **Domain code** uses named types, explicit inputs and state, structured control flow and methods organized around business operations. No raw record offsets, global working-storage blob or paragraph dispatcher in modernized business logic.
- **Boundary adapters** handle record encoding, legacy calls and persistence. Keep observable rounding, truncation, aliasing and cross-call state explicit wherever they affect decisions.
- **Unresolved regions** stay visible. Identify retained COBOL calls, unsupported operations and mechanical fallbacks. Count them as partial migration, not completed Java replacements.

## What exists today

The Rust CLI (`legible translate`) builds an executable reference without an LLM:

- **Byte-exact data layout (`Copybook` / `Working-Storage` / `Linkage`):** Computes exact byte offsets, byte lengths, `OCCURS` strides, `REDEFINES` shared-buffer views, display zoned decimals, binary integers (`COMP` / `COMP-4` / `COMP-5`), and packed decimals (`COMP-3`).
- **Executable Stage-0 Java:** Emits standalone, zero-dependency Java that executes the COBOL `PROCEDURE DIVISION` (`MOVE`, `COMPUTE` / `ADD` / `SUBTRACT` / `MULTIPLY` / `DIVIDE`, `IF` / `EVALUATE`, `PERFORM` / `PERFORM VARYING` / `PERFORM THRU`, `GO TO` / `GO TO DEPENDING ON`, `INITIALIZE`, string/inspect operations, and mocked `READ` / `WRITE` / `CALL` / `EXEC CICS` / `EXEC SQL` hooks) over a deterministic runtime buffer.
- **Boundary Codec & Manifest (`manifest.json`):** Emits a typed Java entrypoint interface, deterministic `byte[] <-> Record` codecs, and an explicit manifest of every external `CALL`, file I/O operation, CICS/SQL boundary, and unresolved `UNKNOWN` (`MCPAREA`, dynamic `CALL variable:...`, opaque embedded blocks).

Stage-0 may look like COBOL written in Java ("JOBOL"). It is an internal simulator, not the target architecture. Hiding it behind a clean Java facade does not count as modernization. Agents still write much of the candidate by hand.

## Proposed division of work

Generate typed record adapters and structured Java for supported logic. Have the model propose names, method boundaries and domain abstractions. Apply those transformations mechanically when their preconditions hold. Ask for Java only for the remaining regions, with explicit inputs, outputs, state and side effects. If shared storage or control flow makes a region unsafe to isolate, keep it together or request review.

For example, an AI can propose extracting `appliesNewAccountLimit`. The compiler should carry over the original predicate, including `!corporate`, rather than asking the model to recreate the exceptions from prose. A change to that predicate requires separate evidence, not just approval of a rename or extraction.

## Why verification is part of translation

Two [recorded failures](FINDINGS.md) set the design requirements:

- **PAYLIMIT:** both first-passing stock candidates matched native COBOL on [18 targeted payments](bench/compositional/results/2026-12-11-agent-candidates/paylimit-native-probe.csv). Later repairs dropped a corporate exception; each final candidate matched 12 and wrongly declined four. Preserve checkpoints and test for regressions. These cases were selected after inspection, not drawn from a blind test.
- **AMLRULES:** the simulator disagreed with the candidate. Native COBOL supported the candidate. A mismatch alone is not an instruction to rewrite Java.

Use the original runtime when available, or a named native compiler and configuration where appropriate. GnuCOBOL is not a substitute for every enterprise dialect. When the source system cannot run locally, use captured outputs and host traces for observed cases, and Stage-0 with explicit mocks for exploration. Label simulator-only agreement separately.

Check agreements as well as disagreements: a simulator and candidate can share a mistake. Compare observable bytes, return codes, external effects and state across calls. Passing finite tests is evidence about the tested cases, not proof of equivalence.

See the [implementation and evaluation plan](PLAN.md) for the next experiment and acceptance criteria.
