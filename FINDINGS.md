# Legible v0 findings: where deterministic COBOL extraction ends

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
- Unit/integration tests cover COPY expansion, unresolved copybooks, commented-out PERFORM exclusion, duplicate/qualified paragraph resolution, and unreachable sections.

These are smoke and targeted structural audits, not proof of compiler-equivalent semantics.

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

### 7. Encoding is currently lossy

Normalization uses UTF-8 lossy decoding. This preserves COBOL structure in ORCA, but Shift-JIS string literals can be mangled in output. Structural extraction is still useful; exact literal preservation requires deterministic encoding detection/decoding.

## Conclusion

The v0 answer: deterministic extraction goes much farther than “just parsing.” It can provide a trustworthy structural spine over thousands of production files in seconds. The places it fails are mostly not grammar problems; they are absent build artifacts, configure-time substitutions, dynamic values, and runtime/control-flow semantics.

The right hybrid design is therefore not “LLM guesses missing structure.” It is:

1. deterministic extraction of everything mechanically knowable;
2. typed unknowns for everything else;
3. an agent or build-aware collector that resolves those unknowns from Makefiles, generated artifacts, configuration, or runtime evidence;
4. feeding those resolutions back as explicit inputs so the trust boundary remains inspectable.

## Immediate v1 candidates

- Decode Shift-JIS/CP930-family source deterministically instead of lossy UTF-8.
- Parse ORCA build metadata enough to generate or ingest `MCPAREA` provenance.
- Add simple deterministic constant propagation for direct `MOVE literal TO variable; CALL variable` chains.
- Improve COPY REPLACING from text substitution to token-aware pseudo-text matching.
- Model CALL USING effects and additional flow verbs.
- Complete the target-level oracle audit for one nasty file: manually verify every extracted edge target and diagnostic in `ORCGM01.CBL`.
- Run X-COBOL breadth corpus and classify failures by deterministic vs environment-dependent causes.
