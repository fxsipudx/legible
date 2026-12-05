# Raw-vs-Legible benchmark harness

This directory contains a preregistered small-screen benchmark for testing whether selective Legible queries improve agent accuracy and reduce context cost compared with raw COBOL or full structural artifacts.

Files:

- `benchmark.json` — machine-readable frozen task set, oracle, scoring checks, model settings, and decision rule
- `PREREGISTRATION.md` — human-readable protocol and limitations
- `run_benchmark.py` — fixture builder, Devin CLI runner, Anthropic tool-use runner, shell-runner fallback, grader, and reporter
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

## Run with Devin CLI (primary registered runner)

Authenticate locally first. Do not paste credentials into this repository or conversation:

```sh
devin auth login
# or, on this machine if devin is not on PATH:
/Applications/Devin.app/Contents/Resources/app/extensions/windsurf/devin/bin/devin auth login
```

If the CLI is installed inside Devin Desktop rather than on `PATH`, either pass `--devin-bin` or use the full binary path. The registered primary model is the exact Devin model UID `swe-2-1-medium` (SWE-2.1 Medium). The runner validates that UID against `devin models list` before starting.

```sh
python3 bench/run_benchmark.py run \
  --out /tmp/legible-bench-run \
  --runner devin
python3 bench/run_benchmark.py report --out /tmp/legible-bench-run
```

On this machine, if `devin` is not on `PATH`:

```sh
python3 bench/run_benchmark.py run \
  --out /tmp/legible-bench-run \
  --runner devin \
  --devin-bin '/Applications/Devin.app/Contents/Resources/app/extensions/windsurf/devin/bin/devin'
```

For a single pilot session before paying for all 18 runs:

```sh
python3 bench/run_benchmark.py run \
  --out /tmp/legible-bench-run \
  --runner devin \
  --program ORCBUPMAIN \
  --condition select \
  --replicate 1
```

Each Devin condition runs in a sandboxed fresh temporary workspace with subagents and documented external config/rule/skill imports disabled. The original repository and benchmark output tree are denied through read permissions. Built-in web tools are denied, sandbox child-process networking is restricted to a nonexistent allowlist domain, and exported ATIF transcripts are automatically scanned for web/network use, denied-root references, and parent traversal. A complete run executes 18 isolated paid model sessions; confirm cost/ACU implications before running. Results are written beside each run (`answer.json`, `run_result.json`, `transcript.atif.json`, `agent.stdout`, `agent.stderr`, `score.json`) and aggregated in `summary.json` and `summary.csv`.

## Run with Anthropic (secondary controlled harness)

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

The secondary controlled model is `claude-sonnet-4-6` at temperature zero. A complete run executes 18 isolated benchmark sessions and makes paid Anthropic API calls; confirm that cost before running. Results are written beside each run (`answer.json`, `run_result.json`, `transcript.json`, `score.json`) and aggregated in `summary.json` and `summary.csv`.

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
