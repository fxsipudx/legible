# Compositional cage benchmark

Does a single-file `verify-java` pass imply the program still behaves correctly inside the real
system? This harness measures it on the core-banking end-of-day (EOD) pipeline, using CTRRULE
(currency transaction report rules, called by batch program CTRSCAN) as the module under test.

Every mechanical mutant of CTRRULE is judged four ways:

| Judge | What it is |
|---|---|
| `ut_failed` | Failures in `UTCTRRUL`, the bank's own unit-test driver, under native GnuCOBOL with the real DATEUTIL |
| `cage_isolated` | `legible verify-java`, 2,000 runs, stock HostEnv mock and stock fuzzer |
| `cage_coupled` | Same, but `CALL 'DATEUTIL'` runs a real callee and inputs follow the module's upstream contracts. Automatic configurations use `verify-java`'s own contract options (`--recorded`, `--domain`, `--boundary`, `--search`, `--callee`); the hand-tuned `CTRRULE.conf` uses `FaithfulDateutil`, valid business dates (`DATE_CONTRACT`) and 1–4 cash items drawn from the bank's real input-day amounts (`AMOUNT_CONTRACT`) |
| `cage_sequential` | Coupled cage plus `verify-java --sequence 4`: each run makes 4 successive calls against one run unit per side (run-unit state comes from `legible translate` itself: storage and index values persist across calls unless the program is `IS INITIAL`) |
| `eod_changed` | Full `scripts/run-eod.sh` with the mutant swapped in for CTRRULE, compared section by section with a baseline run |

The Java candidate for each mutant is `legible translate` of the mutated COBOL, so the cage
judges exactly the behaviour cobc runs.

The module under test is a parameter: `MODULE=CTRRULE` (default), `MODULE=GLDERIVE` or `MODULE=PAYLIMIT`, configured in `modules/<MODULE>.conf` (or `modules/<CONF>.conf` with `CONF=`, e.g. `CONF=CTRRULE-generic MODULE=CTRRULE` for the fully automatic CTRRULE configuration) (unit-test driver, linkage name, coupled callee, upstream contracts). `CONTRACTS` lists the contracts a configuration turns on (`recorded domain boundary search`); `common.sh` maps them to `verify-java` options. Boundary recording is hex (`FUNCTION HEX-OF`), so recorded contracts handle COMP-3 and binary fields. A callee can be coupled through a hand-written contract (`CALLEE_MODE=faithful`, CTRRULE) or through Legible's own translation of the callee (`CALLEE_MODE=translated`, `verify-java --callee`).

The contracts are part of `legible verify-java` (the generated `EquivalenceHarness`, which `--black-box` ships inside `oracle.jar`), so a candidate is checked under them by the same command users run:

```sh
legible verify-java --dir OUT --recorded recorded.txt --domain domain.txt --boundary --search \
  --callee DATEUTIL-TRANSLATION-DIR --sequence 4
```

## Files

- `setup.sh` — builds the bank, the two cage templates, the mutants and a baseline EOD snapshot (and checks the baseline is deterministic)
- `judge.sh ID` — judges one mutant; prints one TSV row
- `run.sh` — setup plus all mutants; TSV on stdout
- `mutgen.pl` — mechanical mutants: relational-operator swaps, numeric literal +1, constant +1, Y/N flips, statement deletion (PROCEDURE DIVISION and VALUE constants only)
- `snap.sh` — logical EOD snapshot: Berkeley DB masters dumped as sorted records; other outputs byte-exact with wall-clock times masked
- `FaithfulDateutil.java` — hand-written DATEUTIL callee (VALD, ADDD, DIFF only), byte-identical to native cobc on 13 edge-case vectors
- `patch-date-contract.pl`, `patch-amount-contract.pl` — the hand-tuned CTRRULE contracts, env-gated patches of a generated `EquivalenceHarness.java` (module-specific by design; everything else is a `verify-java` option)
- `verify-java` contract options (see `CONTRACTS_JAVA` in `src/java.rs`):
  - `--recorded FILE` — linkage inputs recorded at the module boundary during a real EOD run, recombined field- and occurrence-wise, with small numeric nudges
  - `--domain FILE` — field groups redrawn from reference data, with an invalid class (`derive-domain.pl` writes the file from a by-name spec)
  - `--boundary` — runs the oracle once with `CobolRuntime.CMPLOG` on and sets one numeric input to a logged comparison operand, exactly or one unit either side
  - `--search` — branch-distance search: in 5% of runs, hill-climb scalar numeric inputs so the operands of one logged comparison site meet, reaching boundaries that depend on several inputs
  - `--callee DIR` — couples `CALL 'X'` to the `legible translate` output of X in DIR, with one context per callee for the run unit
  - `--sequence K` — K successive calls per run against one run unit per side (one program instance, one host environment, persistent `WORKING-STORAGE` and `INDEXED BY` values)
- Until 2026-12-11 these were Perl patches of the generated harness (`patch-recorded-contract.pl`, `patch-domain-contract.pl`, `patch-boundary-contract.pl`, `patch-search-contract.pl`, `patch-sequence.pl`, in git history); the native options reproduce their verdicts mutant for mutant (FINDINGS.md)
- `hybrid/` — live hybrid EOD: `shim.c` (GnuCOBOL-callable C module that runs a Java candidate in a JVM inside the batch step, with CALLs from the Java going back to COBOL), `LegibleBridge.java`, `hybrid.sh CANDIDATE.java|stage0` (full EOD with the module replaced, section diff against the baseline), `agent.sh REP` (black-box agent workspace and Devin run; `AGENT_LEGIBLE` picks the binary the agent gets), `judge-candidate.sh` (graded, isolated, coupled, sequential and live-EOD verdicts for one candidate)
- Agent checkpoints and native replay (PLAN.md step 1):
  - `hybrid/agent.sh` saves every distinct version of `CandidateProgram.java` while the agent works, to `checkpoints/NNNN.java` plus `index.tsv` (time, sha256). `hybrid/checkpoint-watch.pl` does this from outside the sandbox, so the agent's workspace and tools are unchanged.
  - It also saves a pristine `workspace-template/`, and writes `run.json`: model, CLI version, command, tool/prompt/COBOL/final hashes, harness commit, Java and cobc versions, the dev check, exit code and elapsed time.
  - **Submission rule:** the submitted candidate is the workspace file when the agent exits or is stopped, regardless of its status. Hidden results never select a checkpoint.
- `hybrid/checkpoints.sh RUNDIR [CASES]` labels every checkpoint after the session, in `checkpoints.tsv`:
  - **dev check:** the agent's own `verify-java` check, re-run with the agent's binary.
  - **role:** stub, first-compile, first-pass, edit or final.
  - **from the transcript:** cumulative fresh, cached and output tokens, and how many checks the agent ran on that version.
  - **with CASES:** the native-COBOL exact-match count, and the cases broken or fixed since the previous checkpoint and since the first pass.
- `hybrid/replay.sh CASES OUTDIR [LABEL=]CANDIDATE.java|stage0 ...` compares candidates with **native GnuCOBOL**, independently of Stage-0:
  - `hybrid/replay.c` CALLs the module once per case in one run unit.
  - The native side uses the module's own build. Each candidate runs through `shim.c` in the same COBOL library, so its CALLs reach the real callees.
  - `hybrid/build-shim.sh` builds the shim library and is shared with `hybrid.sh`.
- `fixtures/` — development regression fixtures for `replay.sh`. They are not holdout evidence.
  - `PAYLIMIT-new-account-ach.cases`, generated by `paylimit-new-account-ach.pl`: the 18 ACH payments that expose the corporate new-account exception.
  - `AMLRULES-greylist.cases`: the grey-list counterexample where Stage-0, not the agent, was wrong.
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
MODULE=GLDERIVE CONTRACTS="recorded domain" bench/compositional/run.sh > glderive-domain.tsv
MODULE=PAYLIMIT bench/compositional/run.sh > paylimit.tsv   # recorded + domain + boundary + search contracts
CONF=CTRRULE-generic MODULE=CTRRULE bench/compositional/run.sh > ctrrule-generic.tsv
```

About 4–6 s per mutant (one full EOD run each); roughly 12 minutes for 159 mutants.

## Results

`results/2026-12-08-ctrrule/`: `results.tsv` (one row per mutant; `000` is the unmutated control) and `mutants.tsv` (id, line, operator, before, after). Of 114 mutants that change EOD output, the isolated cage caught 10, the unit tests 93, the coupled cage 113 and the sequential cage 114. The coupled cage's one miss (`019`) is cross-call `WORKING-STORAGE` state, which the sequential cage catches. `results/2026-12-08-glderive/` adds `recorded.txt`, the 170 boundary calls the coupled cage used: of 78 EOD-changing mutants, the isolated cage caught 19, the unit tests 53, the coupled and sequential cages 78. `results/2026-12-08-glderive-domain/` repeats it with the domain contract (`domain.txt`): the sequential cage catches all 109 mutants. `results/2026-12-09-paylimit/` uses only automatic contracts and a translated callee: of 42 EOD-changing mutants the isolated cage caught 39, the unit tests 42, the coupled cage 40, the sequential cage 42. `results/2026-12-09-paylimit-boundary/` adds the boundary contract: the sequential cage catches 142 of 145 mutants (was 127). `results/2026-12-09-ctrrule-generic/` runs CTRRULE with the same automatic configuration: 114 of 114 EOD-changing and 152 of 159 overall (hand-tuned: 142). `results/2026-12-09-paylimit-search/` adds the search contract: 143 of 145, the survivors being two equivalent mutants. `results/2026-12-11-native-contracts/` compares, mutant by mutant, the former Perl contract patches with the native `verify-java` options: identical on all 416 sources. `results/2026-12-11-agent-candidates/` runs agent-written Java (SWE-2.1 Medium, 6 clean runs plus 2 that had the contract options) through all cages and the live EOD: every candidate that passed today's graded check is correct in the live EOD, and the new cage agrees on all 8. Write-up: `FINDINGS.md`, section "Compositional cage check".
