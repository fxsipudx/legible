# Compositional cage benchmark

Does a single-file `verify-java` pass imply the program still behaves correctly inside the real
system? This harness measures it on the core-banking end-of-day (EOD) pipeline, using CTRRULE
(currency transaction report rules, called by batch program CTRSCAN) as the module under test.

Every mechanical mutant of CTRRULE is judged four ways:

| Judge | What it is |
|---|---|
| `ut_failed` | Failures in `UTCTRRUL`, the bank's own unit-test driver, under native GnuCOBOL with the real DATEUTIL |
| `cage_isolated` | `legible verify-java`, 2,000 runs, stock HostEnv mock and stock fuzzer |
| `cage_coupled` | Same, but `CALL 'DATEUTIL'` goes to `FaithfulDateutil` and inputs follow two upstream contracts: valid business dates (`DATE_CONTRACT`) and 1–4 cash items drawn from the bank's real input-day amounts (`AMOUNT_CONTRACT`) |
| `cage_sequential` | Coupled cage plus `SEQUENCE=4`: each run makes 4 successive calls against one persistent `WORKING-STORAGE` (run-unit state comes from `legible translate` itself: storage and index values persist across calls unless the program is `IS INITIAL`) |
| `eod_changed` | Full `scripts/run-eod.sh` with the mutant swapped in for CTRRULE, compared section by section with a baseline run |

The Java candidate for each mutant is `legible translate` of the mutated COBOL, so the cage
judges exactly the behaviour cobc runs.

The module under test is a parameter: `MODULE=CTRRULE` (default), `MODULE=GLDERIVE` or `MODULE=PAYLIMIT`, configured in `modules/<MODULE>.conf` (or `modules/<CONF>.conf` with `CONF=`, e.g. `CONF=CTRRULE-generic MODULE=CTRRULE` for the fully automatic CTRRULE configuration) (unit-test driver, linkage name, coupled callee, upstream contract). Boundary recording is hex (`FUNCTION HEX-OF`), so recorded contracts handle COMP-3 and binary fields. A callee can be coupled through a hand-written contract (`CALLEE_MODE=faithful`, CTRRULE) or through Legible's own translation of the callee (`CALLEE_MODE=translated`, PAYLIMIT).

## Files

- `setup.sh` — builds the bank, the two cage templates, the mutants and a baseline EOD snapshot (and checks the baseline is deterministic)
- `judge.sh ID` — judges one mutant; prints one TSV row
- `run.sh` — setup plus all mutants; TSV on stdout
- `mutgen.pl` — mechanical mutants: relational-operator swaps, numeric literal +1, constant +1, Y/N flips, statement deletion (PROCEDURE DIVISION and VALUE constants only)
- `snap.sh` — logical EOD snapshot: Berkeley DB masters dumped as sorted records; other outputs byte-exact with wall-clock times masked
- `FaithfulDateutil.java` — hand-written DATEUTIL callee (VALD, ADDD, DIFF only), byte-identical to native cobc on 13 edge-case vectors
- `patch-date-contract.pl`, `patch-amount-contract.pl` — add the env-gated input contracts to a generated `EquivalenceHarness.java`
- `patch-sequence.pl` — sequential mode for the sequential cage (`SEQUENCE=K`); run-unit persistence of `WORKING-STORAGE`, `INDEXED BY` values and serial `SEARCH` position is native to `legible translate`. Result directories dated 2026-12-08 were produced before that fix, with an equivalent bench-side patch
- `patch-recorded-contract.pl` — generic upstream contract: linkage inputs recorded at the module boundary during a real EOD run, recombined field-wise (`RECORDED_CONTRACT=1`)
- `patch-domain-contract.pl` — domain contract: field groups redrawn from reference data, with an invalid class (`DOMAIN_CONTRACT=1`); a module's `domain_spec` writes the spec
- `patch-boundary-contract.pl` — boundary contract (`BOUNDARY_CONTRACT=1`): runs the oracle once with `CobolRuntime.CMPLOG` on and sets one numeric input to a logged comparison operand, exactly or one unit either side
- `patch-search-contract.pl` — branch-distance search (`SEARCH_CONTRACT=1`): in 5% of runs, hill-climb scalar numeric inputs so the operands of one logged comparison site meet, reaching boundaries that depend on several inputs
- `field-state-check.sh` — checks the sequential cage sees Java instance state: a leaky field candidate must be caught, a harmless one must pass
- `derive-domain.pl` — resolves a by-name domain spec (`modules/<CONF>.domain`) and the recorded prefix (`RECORD_THROUGH=<field>`) against Legible's `manifest.json`; module configs contain no byte offsets or seed-file column numbers
- `common.sh`, `modules/` — shared helpers and per-module configuration
- `XCALL.cbl` — two sequential CALLs to CTRRULE in one run unit; shows cross-call WORKING-STORAGE state
- `XGLD.cbl` — two override-GL lookups in one run unit; shows serial `SEARCH` continuing from a persisted index
- `results/` — dated runs

## Requirements

- `cargo build --release`
- GnuCOBOL 3.x **with indexed-file support**: `cobc --info` must not say `indexed file handler : disabled`. Homebrew's `gnucobol` (BDB) works. Without it, 280 of 470 programs fail to build.
- A JDK (`JAVAC` / `JAVA` env vars to pick a specific one)
- Berkeley DB `db_dump` (Homebrew `berkeley-db`, or set `DB_DUMP`)
- On this macOS checkout, the toolchain environment from `AGENTS.md`

## Run

```sh
MODULE=CTRRULE  bench/compositional/run.sh > ctrrule.tsv
MODULE=GLDERIVE bench/compositional/run.sh > glderive.tsv   # work dir: /tmp/legible-compositional/$MODULE
MODULE=GLDERIVE COUPLED_ENV="RECORDED_CONTRACT=1 DOMAIN_CONTRACT=1" bench/compositional/run.sh > glderive-domain.tsv
MODULE=PAYLIMIT bench/compositional/run.sh > paylimit.tsv   # recorded + domain + boundary contracts
CONF=CTRRULE-generic MODULE=CTRRULE bench/compositional/run.sh > ctrrule-generic.tsv
```

About 4–6 s per mutant (one full EOD run each); roughly 12 minutes for 159 mutants.

## Results

`results/2026-12-08-ctrrule/`: `results.tsv` (one row per mutant; `000` is the unmutated control) and `mutants.tsv` (id, line, operator, before, after). Of 114 mutants that change EOD output, the isolated cage caught 10, the unit tests 93, the coupled cage 113 and the sequential cage 114. The coupled cage's one miss (`019`) is cross-call `WORKING-STORAGE` state, which the sequential cage catches. `results/2026-12-08-glderive/` adds `recorded.txt`, the 170 boundary calls the coupled cage used: of 78 EOD-changing mutants, the isolated cage caught 19, the unit tests 53, the coupled and sequential cages 78. `results/2026-12-08-glderive-domain/` repeats it with the domain contract (`domain.txt`): the sequential cage catches all 109 mutants. `results/2026-12-09-paylimit/` uses only automatic contracts and a translated callee: of 42 EOD-changing mutants the isolated cage caught 39, the unit tests 42, the coupled cage 40, the sequential cage 42. `results/2026-12-09-paylimit-boundary/` adds the boundary contract: the sequential cage catches 142 of 145 mutants (was 127). `results/2026-12-09-ctrrule-generic/` runs CTRRULE with the same automatic configuration: 114 of 114 EOD-changing and 152 of 159 overall (hand-tuned: 142). `results/2026-12-09-paylimit-search/` adds the search contract: 143 of 145, the survivors being two equivalent mutants. Write-up: `FINDINGS.md`, section "Compositional cage check".
