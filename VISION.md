# Vision: Deterministic Anchor, Caged Agent

Legacy COBOL-to-Java migration has been stuck between two failure modes:

1. **Pure deterministic transpilers produce "JOBOL."** Mechanical rule engines preserve `GO TO` state machines, global working-storage blobs, and raw byte arrays. The generated Java runs, but no Java engineer wants to maintain it.
2. **Pure LLM rewrites produce untrustworthy Java.** An LLM writes clean classes and idiomatic methods, then quietly drops a `COMP-3` sign nibble, miscounts a `REDEFINES` byte offset, or misreads a `PERFORM THRU` exit boundary. Without an executable oracle, you cannot prove equivalence.

Legible combines both and trusts neither where it is weak: **deterministic compilation establishes executable ground truth; an AI agent refactors inside a deterministic equivalence cage.**

---

## Architecture

### Stage 0: Deterministic COBOL-to-Java Compiler (`legible translate`)

Stage 0 is pure Rust — fast, reproducible, and zero-LLM:

- **Byte-exact data layout (`Copybook` / `Working-Storage` / `Linkage`):** Computes exact byte offsets, byte lengths, `OCCURS` strides, `REDEFINES` shared-buffer views, display zoned decimals, binary integers (`COMP` / `COMP-4` / `COMP-5`), and packed decimals (`COMP-3`).
- **Executable Stage-0 Java:** Emits standalone, zero-dependency Java that executes the COBOL `PROCEDURE DIVISION` (`MOVE`, `COMPUTE` / `ADD` / `SUBTRACT` / `MULTIPLY` / `DIVIDE`, `IF` / `EVALUATE`, `PERFORM` / `PERFORM VARYING` / `PERFORM THRU`, `GO TO` / `GO TO DEPENDING ON`, `INITIALIZE`, string/inspect operations, and mocked `READ` / `WRITE` / `CALL` / `EXEC CICS` / `EXEC SQL` hooks) over a deterministic runtime buffer.
- **Boundary Codec & Manifest (`manifest.json`):** Emits a typed Java entrypoint interface, deterministic `byte[] <-> Record` codecs, and an explicit manifest of every external `CALL`, file I/O operation, CICS/SQL boundary, and unresolved `UNKNOWN` (`MCPAREA`, dynamic `CALL variable:...`, opaque embedded blocks).

Stage-0 Java is **not** meant to win beauty contests. Its job is to be **instant, auditable, and executable**.

### Stage 1: Agent as Fixer and Cleaner

Once Stage-0 Java compiles, an AI coding agent has two bounded jobs:

1. **Fixer:** Resolve explicit `UNKNOWN`s recorded in `manifest.json` using surrounding repository context (existing Java services, copybook generators, JCL, CICS tables, SQL schemas).
2. **Cleaner:** Refactor the mechanical Stage-0 Java into idiomatic, maintainable Java (`BigDecimal`, domain methods, structured loops, local state) that fits the target codebase — while implementing the generated target entrypoint.

### Stage 2: Dual Deterministic Lock

No agent-written Java is accepted on faith. Every candidate implementation must pass two deterministic checks:

1. **Static Contract Check:** The candidate compiles cleanly and preserves the generated entrypoint contract and declared external environment interactions.
2. **Behavioral Equivalence Harness (`EquivalenceHarness.java`):** A deterministically seeded fuzzer generates thousands of structured and adversarial inputs — boundary decimals, negative zeros, `REDEFINES` overlaps, table bounds, and deterministic mocked `CALL`/`READ` responses — and runs **Stage-0 Java vs. Candidate Java** head-to-head. Every output buffer byte and every recorded external `CALL` / `WRITE` / `CICS` side-effect trace must match **bit-for-bit**. Any mismatch fails with the exact counterexample seed and byte diff so the agent can fix the bug and re-verify.

---

## Why This Wins on Speed, Tokens, and Correctness

- **Tokens & wall time:** Instead of reading 10,000 lines of raw fixed-format COBOL across dozens of turns and hand-translating every `MOVE` and `PIC` clause from scratch, the agent starts from working Stage-0 Java + a compact structural manifest + instant `javac`/`java` equivalence feedback.
- **Correctness:** An unconstrained LLM port can look clean while failing subtle decimal truncation, sign handling, or control-flow fallthrough. A caged refactor cannot ship a behavioral regression that the equivalence harness can reach.
- **Honesty:** Anything outside static single-program COBOL semantics (`EXEC SQL` query execution, runtime dynamic `CALL` targets, missing build-generated copybooks) is surfaced explicitly in `manifest.json` rather than silently invented.
