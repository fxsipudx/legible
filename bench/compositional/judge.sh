#!/bin/bash
# judge.sh ID -> one TSV line:
#   id  compile  ut_failed  cage_isolated  cage_coupled  eod_rc  eod_changed_sections  cage_sequential
# Judges mutant $OUT/muts/ID.cbl of MODULE. CONF=AUTO discovers the unit test, linkage,
# contracts and callees without a per-module config. EOD_MODE=unseen compares the day2.* and ye.*
# snapshots; the default day1 mode preserves the historical same-day baseline comparison.
. "$(cd "$(dirname "$0")" && pwd)/common.sh"
auto_configure
JAVA_ARGS=()
[ -n "${JAVAC:-}" ] && JAVA_ARGS+=(--javac "$JAVAC")
[ -n "${JAVA:-}" ] && JAVA_ARGS+=(--java "$JAVA")

id=$1; src="$OUT/muts/$id.cbl"; W="$OUT/j/$id"
rm -rf "${W:?}"; mkdir -p "$W"

if ! cobc -m -fixed -I "$CB/src/copybooks" -o "$W/$MODULE.$MODULE_EXT" "$src" > "$W/cobc.log" 2>&1; then
  printf "%s\tstillborn\t-\t-\t-\t-\t-\t-\n" "$id"; exit 0
fi
make_lib "$W/lib" "$W/$MODULE.$MODULE_EXT"

if [ -n "$UT" ] && [ -x "$CB/build/bin/$UT" ]; then
  ut_rc=0
  ut_out=$(cd "$W" && COB_LIBRARY_PATH="$W/lib" run_bounded "$LEGIBLE_UT_TIMEOUT" "$CB/build/bin/$UT" 2>&1) || ut_rc=$?
  if [ "$ut_rc" = 124 ]; then
    ut=timeout
  else
    ut=$(printf '%s\n' "$ut_out" | grep -o 'FAILED=[0-9]*' | sed 's/FAILED=0*//; s/^$/0/')
    [ -z "$ut" ] && ut=crash
  fi
else
  ut=-
fi

"$ROOT/target/release/legible" translate "$src" --to java --out-dir "$W/tr" \
  --copy-path "$CB/src/copybooks" --source-format fixed > "$W/tr.log" 2>&1
cage() { # $1 template dir, $2 cage name; remaining args: verify-java options
  local t=$1 d="$W/$2"; shift 2
  mkdir -p "$d"; cp "$t"/*.java "$t/manifest.json" "$d"/
  sed 's/public class Stage0Program/public class CandidateProgram/' "$W/tr/Stage0Program.java" > "$d/CandidateProgram.java"
  # shellcheck disable=SC2086 # ENVS: the hand-tuned configuration's env gates (COUPLED_ENV)
  local r; r=$(cd "$ROOT" && env -u DATE_CONTRACT -u AMOUNT_CONTRACT ${ENVS:-} \
    target/release/legible verify-java --dir "$d" --runs 2000 --seed 1 --concise "$@" "${JAVA_ARGS[@]}" 2>&1 | grep -o 'status=[a-z]*' | head -1)
  case $r in status=ok) echo pass ;; status=mismatch | status=timeout) echo KILL ;; *) echo err ;; esac
}
build_contract_args
a=$(cage "$OUT/cage-mock" cage-mock)
d=$(ENVS="${COUPLED_ENV:-}" cage "$OUT/cage-coupled" cage-coupled "${CONTRACT_ARGS[@]}")
q=$(ENVS="${COUPLED_ENV:-}" cage "$OUT/cage-coupled" cage-sequential "${CONTRACT_ARGS[@]}" --sequence "${SEQUENCE_LEN:-4}")

run_eod_eval "$W/lib" "$W" "$W/snap"; rc=$?
if [ "$rc" = 124 ]; then
  changed=timeout
else
  changed=$(diff -rq "$OUT/snap-base" "$W/snap" 2>&1 | sed -E 's#^Files .*/snap-base/([^ ]+) and .*#\1#; s#^Only in [^:]*: ##' | sort -u | paste -sd, -)
  [ -z "$changed" ] && changed=none
fi
printf "%s\tok\t%s\t%s\t%s\t%s\t%s\t%s\n" "$id" "$ut" "$a" "$d" "$rc" "$changed" "$q"
