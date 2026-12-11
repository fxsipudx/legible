# Preregistration: Zero-Config Blind Holdout on Unseen EOD Workloads

- **Frozen code & harness commit:** `30714c4bc3a84389d0f2480d7ca1d8b4354de935` (`30714c4`)
- **Pre-freeze blindness audit:** `auto-domain.pl`, `perturb-inputs.pl`, and `CONF=AUTO` / `EOD_MODE=unseen` were built and smoke-tested exclusively against the burned Development Set (`PAYLIMIT`, `GLDERIVE`, `CTRRULE`) with all 17 untouched EOD rule modules blocked by Devin sandbox `permissions.deny` (`0` holdout file references verified in the build ATIF transcript).

## 1. Module Split

- **Development Set (burned during design, reported separately for comparison):**
  `CTRRULE`, `GLDERIVE`, `PAYLIMIT`
- **Excluded (opened in earlier `cobc` benchmarks):**
  `FEECALC`, `ODDECIDE`, `REGCCHLD`, `REGDCHK`, `OFACSCRN`
- **Locked Blind Holdout Set (6 largest remaining EOD-called modules in `corpora/core-banking/src/cobol/rules/` by line count):**
  1. `AMLRULES` (540 lines, called by `AMLMON` step `08C`)
  2. `TRANVAL` (431 lines, called by `TRANEDIT` step `04`)
  3. `STRCRULE` (352 lines, called by `STRUCTUR` step `08B`)
  4. `CUTOFF` (297 lines, called by `PAYPROC` step `03`)
  5. `DELQBKT` (284 lines, called by `LNDELQ` step `15B`)
  6. `AMORTCLC` (283 lines, called by `LNBILL` step `15A`)

## 2. Anti-Overfitting Locks

1. **Zero per-module human configuration (`CONF=AUTO`):** No `.conf` or `.domain` file exists for any holdout module. `LINKAGE`, `RECORD_LEN`, unit-test driver, static `--callee` translations, and `domain.txt` groups are derived mechanically.
2. **Train Day != Test Days (`EOD_MODE=unseen`):** `--recorded` observes Seed Day 1 (`2026-09-30`) only. Ground-truth EOD evaluation runs strictly on two unseen scenarios with deterministically perturbed transaction/ACH/payment feeds (`perturb-inputs.pl` seed `99999`):
   - `day2.*`: second consecutive business day (`2026-10-01`) after clean baseline Day-1 state advance, and
   - `ye.*`: year-end cycle (`2026-12-31`, triggering month-end `16x` and year-end `17` steps).
3. **Zero post-freeze edits:** No edits to `src/` or `bench/compositional/` are permitted during or after running the 6 holdout modules. Any setup failure, unhandled statement, surviving mutant, agent failure, or live-EOD section diff is reported verbatim.
   - *Infrastructure timeout guard (`c58a2ad`, added before any holdout `results.tsv` existed):* Mechanical loop mutations in `AMLRULES` spun native `cobc` processes in unbounded infinite loops. Process-group + kernel `ulimit -t` timeouts (`verify-java --timeout-ms` and `run-bounded.pl`) were added with zero changes to translation, contract derivation, or mutant generation; `0` rows across all 9 modules hit the outer script fallback, so every cage verdict in `results.tsv` comes from an actual cage execution.

## 3. Endpoints

- **Endpoint A (Mutant Sensitivity on Unseen EOD):** Fraction of unseen-EOD-changing mechanical mutants (`mutgen.pl`) killed by `cage_isolated`, `ut`, `cage_coupled`, and `cage_sequential` (`--sequence 4`, `2,000` runs, seed `1`) under `CONF=AUTO EOD_MODE=unseen`.
- **Endpoint B (Blind `swe-2-1-medium` Clean-Room Java in Live Unseen EOD):** 6 isolated `swe-2-1-medium` `--black-box` translation sessions (1 per holdout module, repo & sibling dirs denied), evaluated in live `EOD_MODE=unseen` via `hybrid/hybrid.sh` (`0` changed sections across all `124` `day2.*` + `ye.*` logical snapshot sections = pass).
