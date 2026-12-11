# Legible agent notes

## Verification

- Format: `cargo fmt -- --check`
- Tests: `cargo test`
- Release build: `cargo build --release`
- ORCA smoke test:
  `target/release/legible corpora/orca/cobol/orca00/ORCGM01.CBL --copy-path corpora/orca/cobol/copy --out /tmp/orcgm01.legible`
- ORCA batch test:
  `target/release/legible --batch corpora/orca/cobol --out-dir /tmp/legible-orca-out --copy-path corpora/orca/cobol/copy --jobs 8`
- ORCA index & query smoke test:
  `target/release/legible --index corpora/orca/cobol --out-dir /tmp/legible-orca-index --copy-path corpora/orca/cobol/copy --jobs 8 && target/release/legible --index-dir /tmp/legible-orca-index --index-query summary --index-query impact:CPSK3101.INC --index-query closure:ORCSTEIKI01`
- ORCA deterministic probe/context measurement:
  `scripts/orca_context_probe.sh`
- Benchmark harness tests:
  `python3 -m unittest bench/test_benchmark.py bench/test_xprog.py -v`
- Benchmark v2 & xprog oracle audits:
  `python3 bench/audit_v2_oracle.py && python3 bench/audit_xprog_oracle.py`

## macOS build note

On this machine the active Xcode installation has not accepted the license, and the newest Command Line Tools SDK is incompatible with the installed linker. Builds/tests here need:

```sh
export DEVELOPER_DIR=/Library/Developer/CommandLineTools
export SDKROOT=/Library/Developer/CommandLineTools/SDKs/MacOSX15.sdk
export PATH="$HOME/.cargo/bin:$PATH"
```

Do not commit those machine-specific environment settings to Cargo config.

## Local corpora

`corpora/` is intentionally gitignored. The ORCA mirror currently lives at `corpora/orca`.

## Mandatory bounded execution (no infinite loops)

Never execute untrusted/mutated COBOL binaries, JVM harnesses, or agent sub-processes without an enforced process-group timeout:
- `legible verify-java` enforces a process-group wall-clock timeout by default (`60000` ms; override with `--timeout-ms MS` or `LEGIBLE_VERIFY_TIMEOUT_MS`), killing `-PGID` and exiting `124` (`status=timeout`).
- Shell scripts executing native `cobc` drivers, unit tests, or EOD pipelines must invoke them via `bench/compositional/run-bounded.pl <wall_secs> <cmd...>` (`run_bounded` in `bench/compositional/common.sh`), which creates a new session (`setsid`), applies a kernel `ulimit -t` CPU ceiling, and kills `-PGID` with exit `124` on timeout.
- Python benchmark runners spawning `subprocess` children must always set `start_new_session=True`, pass an explicit `timeout=`, and call `os.killpg(proc.pid, signal.SIGKILL)` on `TimeoutExpired`.

