#!/bin/bash
# agent.sh REP -> has a coding agent write idiomatic Java for MODULE, the way a migration team
# would today: black-box workspace (oracle.jar, layout.txt, COBOL source and copybooks), iterate
# against the stock isolated cage (`verify-java --valid-only --standalone-candidate`) until it
# passes. Same prompt template and sandbox as bench/run_benchmark.py's black-box condition.
# Result: $OUT/agent/rep$REP/{CandidateProgram.java,prompt.md,transcript.atif.json,agent.*,run.tsv,
#   run.json, checkpoints/, workspace-template/}. checkpoints/ holds every distinct version of
#   CandidateProgram.java the agent wrote (checkpoint-watch.pl, outside the sandbox); label and
#   replay them with checkpoints.pl. Submission rule (fixed before any run): the submitted
#   candidate is the workspace's CandidateProgram.java when the agent exits or is stopped,
#   whatever its verification status; no checkpoint is ever selected by hidden results.
# Env: DEVIN (CLI path), AGENT_MODEL (default swe-2-1-medium), AGENT_TIMEOUT (seconds, 1200).
#      AGENT_LEGIBLE: the legible binary the agent gets (black-box translation and tools/legible).
#      Use a build without the contract options (e.g. commit caec60a) for the stock condition: the
#      agent reads `verify-java --help` and the binary itself, and will use whatever it finds.
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
rep=$1
DEVIN="${DEVIN:-/Applications/Devin.app/Contents/Resources/app/extensions/windsurf/devin/bin/devin}"
MODEL="${AGENT_MODEL:-swe-2-1-medium}"
TOOL="${AGENT_LEGIBLE:?set AGENT_LEGIBLE to the legible binary the agent gets}"
R="$OUT/agent/rep$rep"; rm -rf "${R:?}"; mkdir -p "$R"
WS=$(mktemp -d /tmp/legible-agent-XXXXXX)/workspace; mkdir -p "$WS/src" "$WS/copybooks" "$WS/tools"

"$TOOL" translate "$MODULE_SRC" --to java --out-dir "$WS" --black-box \
  --copy-path "$CB/src/copybooks" --source-format fixed > /dev/null
cp "$MODULE_SRC" "$WS/src/$MODULE.cbl"
for c in $(grep -io '^ \{6,\}COPY \+[A-Z0-9-]\+' "$MODULE_SRC" | awk '{print toupper($2)}' | sort -u); do
  for f in "$CB/src/copybooks/$c" "$CB/src/copybooks/$c.cpy" "$CB/src/copybooks/$c.CPY"; do
    [ -f "$f" ] && cp "$f" "$WS/copybooks/"
  done
done
cp "$TOOL" "$WS/tools/legible"
read -r linkname linklen < <(perl -MJSON::PP -0e 'my $p = decode_json(<>)->{linkage_params}[0]; print "$p->{name} $p->{byte_length}\n"' < "$OUT/translate/manifest.json")
calls=$( { grep -o "CALL '[A-Z0-9-]*'" "$MODULE_SRC" || true; } | sort -u | sed "s/CALL '\(.*\)'/\`\1\`/" | paste -sd, - | sed 's/,/, /g')
if [ -n "$calls" ]; then
  calls_line="- External calls ($calls): \`ctx.env.call(\"<TARGET>\", argByteArrays...)\` (mutates passed \`byte[]\` args in place; copy back into caller fields). The called programs stay in COBOL; do not reimplement them."
else
  calls_line="- External calls: none."
fi

cat > "$WS/prompt.md" <<EOF
You are translating an unseen legacy mainframe COBOL program (\`$MODULE\`) into clean, behaviorally equivalent Java.

Available materials: raw COBOL source at \`src/$MODULE.cbl\`, resolved copybooks under \`copybooks/\`, \`CobolRuntime.java\`, \`ProgramContract.java\`, compact byte-offset summary \`layout.txt\`, precompiled \`oracle.jar\`, and \`tools/legible\`.
Workflow: read \`src/$MODULE.cbl\` and \`layout.txt\` (exact byte offsets, lengths, PICs, COMP-3/REDEFINES), write clean structured idiomatic Java directly in \`CandidateProgram.java\`, and run the black-box verifier:
  \`tools/legible verify-java --dir . --runs 500 --seed 1 --valid-only --standalone-candidate\`
until it passes with \`status=ok\`! Note: \`tools/legible\` in this environment ONLY supports \`verify-java\` — translation/reference generation is not available, so do not attempt it. Do NOT inspect, decompile, or disassemble \`oracle.jar\` — rely on the COBOL source, \`layout.txt\`, and \`verify-java\`'s counterexamples.

Target file to edit: \`CandidateProgram.java\` (implementing \`ProgramContract.execute(ProgramContext ctx)\`).

Runtime & HostEnv contract (defined in \`ProgramContract.java\` and \`CobolRuntime.java\`, which you must NOT modify):
- Linkage parameters (\`PROCEDURE DIVISION USING\`): \`$linkname\` ($linklen bytes) — access via \`ctx.arg(0, "$linkname", $linklen)\`.
- Return code (\`RETURN-CODE\`): assign \`ctx.returnCode\` (int).
- Files: none.
$calls_line
- Display: \`ctx.env.display(text)\`
- Current date (\`FUNCTION CURRENT-DATE\`): \`ctx.env.currentDate()\` (21-char COBOL timestamp string; NEVER use system wall-clock time).
- OpenJDK \`javac\` and \`java\` are at \`/opt/homebrew/opt/openjdk/bin/\` (pass \`-J-XX:-UsePerfData\` to \`javac\` and \`-XX:-UsePerfData\` to \`java\`).
- Web and network tools (\`web_search\`, \`webfetch\`, \`curl\`) are disabled in this sandbox; do NOT call them.

Strict requirements:
- Write clean, structured, human-readable Java methods and local state in \`CandidateProgram.java\`.
- Do NOT reference \`Stage0Program\` and do NOT copy/emit a \`switch (pc)\` / \`PerformFrame\` / \`ExecState\` / \`runRange(\` / \`st.mem(\` paragraph state machine.
- Do NOT modify \`CobolRuntime.java\` or \`ProgramContract.java\` (grading uses fresh copies of all other files and tests ONLY your \`CandidateProgram.java\` across 2,000 held-out valid inputs!).
EOF

cat > "$WS/../devin-config.json" <<EOF
{
  "subagents_enabled": false,
  "read_config_from": {"agents_standard": false, "cursor": false, "windsurf": false, "claude": false, "copilot": false, "codex": false, "kiro": false, "opencode": false, "zed": false, "cloud": false},
  "sandbox": {"allowed_domains": ["invalid.invalid"], "network_mode": "limited"},
  "permissions": {
    "deny": ["Read($ROOT/**)", "Read($OUT/**)", "Read(~/.ssh/**)", "Read(~/.aws/**)", "Read(~/.config/devin/**)", "Read(~/.local/share/devin/**)", "webfetch", "web_search", "Fetch(http://*)", "Fetch(https://*)"],
    "allow": ["Read($WS/**)", "Write($WS/**)"]
  }
}
EOF

cp "$WS/prompt.md" "$R/"
# pristine workspace (minus the tool binary) to re-run the agent's own check on each checkpoint
mkdir -p "$R/workspace-template"
(cd "$WS" && tar cf - --exclude ./tools --exclude ./CandidateProgram.java .) | (cd "$R/workspace-template" && tar xf -)
cp "$WS/CandidateProgram.java" "$R/workspace-template/CandidateProgram.stub.java"
perl "$HERE/hybrid/checkpoint-watch.pl" "$WS/CandidateProgram.java" "$R/checkpoints" &
watcher=$!
started=$(date +%s); rc=0
# watchdog: the CLI ignores SIGALRM, so kill it from outside after AGENT_TIMEOUT seconds
( cd "$WS" && exec "$DEVIN" --sandbox --permission-mode autonomous --process-model in-process \
    --model "$MODEL" --config "$WS/../devin-config.json" --print --prompt-file "$WS/prompt.md" \
    --export "$WS/../transcript.atif.json" --respect-workspace-trust false > "$R/agent.stdout" 2> "$R/agent.stderr" ) &
agent=$!
( sleep "${AGENT_TIMEOUT:-1200}"; kill -TERM "$agent" 2>/dev/null; sleep 10; kill -KILL "$agent" 2>/dev/null ) &
watchdog=$!
wait "$agent" || rc=$?
pkill -P "$watchdog" 2>/dev/null || true; kill "$watchdog" 2>/dev/null || true; wait "$watchdog" 2>/dev/null || true
elapsed=$(( $(date +%s) - started ))
touch "$R/checkpoints/STOP"; wait "$watcher" 2>/dev/null || true; rm -f "$R/checkpoints/STOP"
cp "$WS/CandidateProgram.java" "$R/" 2>/dev/null || true
cp "$WS/../transcript.atif.json" "$R/" 2>/dev/null || true
printf "%s\trep%s\t%s\t%s\t%s\t%s\n" "$MODULE" "$rep" "$MODEL" "$rc" "$elapsed" "$(shasum -a 256 "$TOOL" | cut -c1-12)" > "$R/run.tsv"
sha() { if [ -f "$1" ]; then shasum -a 256 "$1" | cut -d' ' -f1; else echo -; fi; }
perl -MJSON::PP -e 'my %h = @ARGV; print JSON::PP->new->canonical->pretty->encode(\%h)' -- \
  module "$MODULE" rep "$rep" model "$MODEL" exit_code "$rc" started_epoch "$started" elapsed_s "$elapsed" \
  timeout_s "${AGENT_TIMEOUT:-1200}" agent_cli "$DEVIN" agent_cli_version "$("$DEVIN" --version 2>/dev/null | head -1)" \
  agent_command "devin --sandbox --permission-mode autonomous --process-model in-process --model $MODEL --config devin-config.json --print --prompt-file prompt.md --export transcript.atif.json --respect-workspace-trust false" \
  tool_binary "$TOOL" tool_sha256 "$(sha "$TOOL")" prompt_sha256 "$(sha "$R/prompt.md")" \
  cobol_source "${MODULE_SRC#"$ROOT/"}" cobol_sha256 "$(sha "$MODULE_SRC")" final_sha256 "$(sha "$R/CandidateProgram.java")" \
  checkpoints "$(grep -c . "$R/checkpoints/index.tsv" 2>/dev/null || echo 0)" \
  harness_commit "$(git -C "$ROOT" rev-parse HEAD)" harness_dirty "$(git -C "$ROOT" status --porcelain -- bench src | grep -c . || true)" \
  java_version "$(/opt/homebrew/opt/openjdk/bin/java -version 2>&1 | grep -v "^Picked up" | head -1)" cobc_version "$(cobc --version | head -1)" \
  dev_check "tools/legible verify-java --dir . --runs 500 --seed 1 --valid-only --standalone-candidate" \
  > "$R/run.json"
cat "$R/run.tsv"
