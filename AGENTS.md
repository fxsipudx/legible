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
