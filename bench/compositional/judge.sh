#!/bin/bash
# judge.sh ID -> one TSV line:
#   id  compile  ut_failed  cage_isolated  cage_coupled  eod_rc  eod_changed_sections  cage_sequential
# Judges for mutant $OUT/muts/ID.cbl:
#   ut_failed      UTCTRRUL (real caller, real DATEUTIL) under native cobc
#   cage_isolated  verify-java, stock mock, stock fuzzer
#   cage_coupled   verify-java, FaithfulDateutil + DATE_CONTRACT + AMOUNT_CONTRACT
#   cage_sequential  coupled cage, SEQUENCE_LEN (default 4) successive calls per run, persistent WORKING-STORAGE
#   eod_*          full EOD (scripts/run-eod.sh) with the mutant swapped in for CTRRULE,
#                  compared section by section (byte-exact) to $OUT/snap-base/
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
CB="$ROOT/corpora/core-banking"; OUT="${OUT:-/tmp/legible-compositional}"
JAVA_ARGS=()
[ -n "${JAVAC:-}" ] && JAVA_ARGS+=(--javac "$JAVAC")
[ -n "${JAVA:-}" ] && JAVA_ARGS+=(--java "$JAVA")

id=$1; src="$OUT/muts/$id.cbl"; W="$OUT/j/$id"
rm -rf "${W:?}"; mkdir -p "$W/lib"

if ! cobc -m -fixed -I "$CB/src/copybooks" -o "$W/CTRRULE.dylib" "$src" > "$W/cobc.log" 2>&1; then
  printf "%s\tstillborn\t-\t-\t-\t-\t-\t-\n" "$id"; exit 0
fi
ext=$(cobc --info | awk -F: '/COB_MODULE_EXT/{gsub(/ /,"",$2); print $2}')
for f in "$CB"/build/lib/*; do [ "$(basename "$f")" = "CTRRULE.$ext" ] || ln -s "$f" "$W/lib/"; done
cp "$W/CTRRULE.dylib" "$W/lib/CTRRULE.$ext"

ut=$(cd "$W" && COB_LIBRARY_PATH="$W/lib" "$CB/build/bin/UTCTRRUL" 2>&1 | grep -o 'FAILED=[0-9]*' | sed 's/FAILED=0*//; s/^$/0/')
[ -z "$ut" ] && ut=crash

"$ROOT/target/release/legible" translate "$src" --to java --out-dir "$W/tr" \
  --copy-path "$CB/src/copybooks" --source-format fixed > "$W/tr.log" 2>&1
cage() { # $1 template dir; remaining args: env assignments
  local t=$1; shift; local d="$W/$(basename "$t")"
  mkdir -p "$d"; cp "$t"/*.java "$t/manifest.json" "$d"/
  sed 's/public class Stage0Program/public class CandidateProgram/' "$W/tr/Stage0Program.java" > "$d/CandidateProgram.java"
  if [ "$(basename "$t")" = cage-sequential ]; then
    perl "$HERE/persist-storage.pl" "$d/CandidateProgram.java" > "$d/c.tmp" && mv "$d/c.tmp" "$d/CandidateProgram.java"
  fi
  local r; r=$(cd "$ROOT" && env -u DATE_CONTRACT -u AMOUNT_CONTRACT "$@" target/release/legible verify-java \
    --dir "$d" --runs 2000 --seed 1 --concise "${JAVA_ARGS[@]}" 2>&1 | grep -o 'status=[a-z]*' | head -1)
  case $r in status=ok) echo pass ;; status=mismatch) echo KILL ;; *) echo err ;; esac
}
a=$(cage "$OUT/cage-mock")
d=$(cage "$OUT/cage-faithful" DATE_CONTRACT=1 AMOUNT_CONTRACT=1)
q=$(cage "$OUT/cage-sequential" DATE_CONTRACT=1 AMOUNT_CONTRACT=1 SEQUENCE="${SEQUENCE_LEN:-4}")

R="$W/root"; mkdir -p "$R/build"
for x in "$CB"/*; do [ "$(basename "$x")" = build ] || ln -s "$x" "$R/"; done
ln -s "$CB/build/bin" "$R/build/bin"; ln -s "$W/lib" "$R/build/lib"
export CB_ROOT="$R" CB_WORK="$W/work"
"$CB/scripts/init-data.sh" > /dev/null 2>&1
"$CB/scripts/run-eod.sh" > "$W/eod.log" 2>&1; rc=$?
"$HERE/snap.sh" "$CB_WORK" "$W/snap"
changed=$(diff -rq "$OUT/snap-base" "$W/snap" 2>&1 | sed -E 's#^Files .*/snap-base/([^ ]+) and .*#\1#; s#^Only in [^:]*: ##' | sort -u | paste -sd, -)
[ -z "$changed" ] && changed=none
printf "%s\tok\t%s\t%s\t%s\t%s\t%s\t%s\n" "$id" "$ut" "$a" "$d" "$rc" "$changed" "$q"
