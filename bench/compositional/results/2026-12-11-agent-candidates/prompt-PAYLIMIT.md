You are translating an unseen legacy mainframe COBOL program (`PAYLIMIT`) into clean, behaviorally equivalent Java.

Available materials: raw COBOL source at `src/PAYLIMIT.cbl`, resolved copybooks under `copybooks/`, `CobolRuntime.java`, `ProgramContract.java`, compact byte-offset summary `layout.txt`, precompiled `oracle.jar`, and `tools/legible`.
Workflow: read `src/PAYLIMIT.cbl` and `layout.txt` (exact byte offsets, lengths, PICs, COMP-3/REDEFINES), write clean structured idiomatic Java directly in `CandidateProgram.java`, and run the black-box verifier:
  `tools/legible verify-java --dir . --runs 500 --seed 1 --valid-only --standalone-candidate`
until it passes with `status=ok`! Note: `tools/legible` in this environment ONLY supports `verify-java` — translation/reference generation is not available, so do not attempt it. Do NOT inspect, decompile, or disassemble `oracle.jar` — rely on the COBOL source, `layout.txt`, and `verify-java`'s counterexamples.

Target file to edit: `CandidateProgram.java` (implementing `ProgramContract.execute(ProgramContext ctx)`).

Runtime & HostEnv contract (defined in `ProgramContract.java` and `CobolRuntime.java`, which you must NOT modify):
- Linkage parameters (`PROCEDURE DIVISION USING`): `PAY-LIMIT-PARMS` (161 bytes) — access via `ctx.arg(0, "PAY-LIMIT-PARMS", 161)`.
- Return code (`RETURN-CODE`): assign `ctx.returnCode` (int).
- Files: none.
- External calls (`DATEUTIL`): `ctx.env.call("<TARGET>", argByteArrays...)` (mutates passed `byte[]` args in place; copy back into caller fields). The called programs stay in COBOL; do not reimplement them.
- Display: `ctx.env.display(text)`
- Current date (`FUNCTION CURRENT-DATE`): `ctx.env.currentDate()` (21-char COBOL timestamp string; NEVER use system wall-clock time).
- OpenJDK `javac` and `java` are at `/opt/homebrew/opt/openjdk/bin/` (pass `-J-XX:-UsePerfData` to `javac` and `-XX:-UsePerfData` to `java`).
- Web and network tools (`web_search`, `webfetch`, `curl`) are disabled in this sandbox; do NOT call them.

Strict requirements:
- Write clean, structured, human-readable Java methods and local state in `CandidateProgram.java`.
- Do NOT reference `Stage0Program` and do NOT copy/emit a `switch (pc)` / `PerformFrame` / `ExecState` / `runRange(` / `st.mem(` paragraph state machine.
- Do NOT modify `CobolRuntime.java` or `ProgramContract.java` (grading uses fresh copies of all other files and tests ONLY your `CandidateProgram.java` across 2,000 held-out valid inputs!).
