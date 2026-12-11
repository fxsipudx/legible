#!/bin/bash
# judge-candidate.sh CANDIDATE.java LABEL -> one TSV line:
#   module  label  graded  isolated  coupled  sequential  eod_rc  shim_errors  eod_changed
# graded      what the agent was told it is graded on: isolated cage, --valid-only, 2,000 runs
# isolated    the bench's isolated cage (stock fuzzer incl. invalid data), 2,000 runs
# coupled     + the module's contracts (CONTRACT_ARGS)
# sequential  + --sequence 4
# eod_*       the candidate in the live EOD through the C/JNI shim (hybrid.sh)
# Every cage run uses --standalone-candidate. Needs a prepared $OUT (setup.sh).
set -uo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
# Same contract setup as judge.sh: CONF=AUTO discovers linkage, contracts and callees.
auto_configure
build_contract_args
cand=$1; label=$2
J=(); [ -n "${JAVAC:-}" ] && J+=(--javac "$JAVAC"); [ -n "${JAVA:-}" ] && J+=(--java "$JAVA")
W="$OUT/judged/$label"; rm -rf "${W:?}"; mkdir -p "$W"
cage() { # $1 template, $2 name, rest: verify-java options; prints the status with the first failing run
  local d="$W/$2"; mkdir -p "$d"; cp "$1"/*.java "$1/manifest.json" "$d"/
  cp "$cand" "$d/CandidateProgram.java"; shift 2
  (cd "$ROOT" && target/release/legible verify-java --dir "$d" --runs 2000 --seed 1 --standalone-candidate "$@" \
    ${J[@]+"${J[@]}"} > "$d.out" 2>&1)
  grep -o 'status=[a-z]*\( runs=[0-9]*\)\?\( run=[0-9]*\)\?\( seed=[0-9]*\)\?\( call=[0-9]*\)\?\( phase=[a-z]*\)\?' "$d.out" | head -1 | sed 's/^$/none/' | grep . || echo "status=none"
}
g=$(cage "$OUT/cage-mock" graded --valid-only)
i=$(cage "$OUT/cage-mock" isolated)
c=$(cage "$OUT/cage-coupled" coupled ${CONTRACT_ARGS[@]+"${CONTRACT_ARGS[@]}"})
s=$(cage "$OUT/cage-coupled" sequential ${CONTRACT_ARGS[@]+"${CONTRACT_ARGS[@]}"} --sequence 4)
e=$("$HERE/hybrid/hybrid.sh" "$cand" "$label" | cut -f2-)
printf "%s\t%s\t%s\t%s\t%s\t%s\t%s\n" "$MODULE" "$label" "$g" "$i" "$c" "$s" "$e"
