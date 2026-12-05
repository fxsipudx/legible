# Raw-vs-Legible benchmark harness

This directory contains a preregistered small-screen benchmark for testing whether selective Legible queries improve agent accuracy and reduce context cost compared with raw COBOL or full structural artifacts.

Files:

- `benchmark.json` — machine-readable frozen task set, oracle, scoring checks, model settings, and decision rule
- `PREREGISTRATION.md` — human-readable protocol and limitations
- `run_benchmark.py` — fixture builder, Anthropic tool-use runner, shell-runner fallback, grader, and reporter
- `test_benchmark.py` — unit tests for config, scoring, prompts, decoding, and sandbox behavior

## Prepare fixtures

Requires the release binary and local ORCA corpus:

```sh
cargo build --release
python3 bench/run_benchmark.py prepare --out /tmp/legible-bench-run
```

The prepared layout is:

```text
PROGRAM/CONDITION/repN/
```

Each run directory is isolated and contains only the materials assigned to that condition.

## Run with Anthropic

Set the key in the environment or in a local `chmod 600` key file. Never paste it into chat, shell command templates, prompts, or committed files:

```sh
read -s ANTHROPIC_API_KEY
export ANTHROPIC_API_KEY
python3 bench/run_benchmark.py run \
  --out /tmp/legible-bench-run \
  --runner anthropic
python3 bench/run_benchmark.py report --out /tmp/legible-bench-run
```

Or:

```sh
python3 bench/run_benchmark.py run \
  --out /tmp/legible-bench-run \
  --runner anthropic \
  --api-key-file /path/to/chmod-600-key-file
```

The registered model is `claude-sonnet-4-6` at temperature zero. A complete run executes 18 isolated benchmark sessions and makes paid Anthropic API calls; confirm that cost before running. Results are written beside each run (`answer.json`, `run_result.json`, `transcript.json`, `score.json`) and aggregated in `summary.json` and `summary.csv`.

## Shell-runner fallback

The shell runner exists for portability and plumbing tests:

```sh
python3 bench/run_benchmark.py run \
  --out /tmp/legible-bench-run \
  --runner shell \
  --agent-command 'your-agent --prompt {prompt_file} --output {answer_file}'
```

Placeholders are `{prompt_file}`, `{answer_file}`, and `{workdir}`. The command runs with the isolated run directory as its working directory and must write `answer.json`.

Do not embed secrets in the command template. The shell runner does not provide token accounting or a strict tool sandbox, so it is not valid for the registered conclusions.

## Verify harness tests

```sh
python3 -m unittest bench/test_benchmark.py -v
```
