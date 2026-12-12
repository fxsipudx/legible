#!/bin/bash
# replay.sh CASES OUTDIR [LABEL=]CANDIDATE.java|stage0 ... -> compares each candidate with native
# COBOL on the cases in CASES, independently of Stage-0 and of verify-java.
#
# Native: the module's own GnuCOBOL build. Candidate: the same COBOL library directory with
# $MODULE replaced by the C/JNI shim (build-shim.sh), so CALLs the Java makes reach the real
# COBOL callees. Both run every case in file order in one run unit (hybrid/replay.c).
#
# CASES: `LABEL<TAB>HEX` per line (the USING parameter at entry; see replay.c).
# Writes OUTDIR/native.out, OUTDIR/<label>.out, and prints/writes OUTDIR/summary.tsv:
#   label  cases  exact  differ  status  differing_cases
# status: ok | javac-failed | shim-build-failed | crashed (fewer outputs than cases) | timeout
# Needs MODULE (and OUT, where translate/ is created if missing). Bounded per AGENTS.md.
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
cases=$1; R=$2; shift 2
mkdir -p "$R"
T="$OUT/translate"
if [ ! -f "$T/manifest.json" ]; then
  mkdir -p "$OUT"
  "$ROOT/target/release/legible" translate "$MODULE_SRC" --to java --out-dir "$T" \
    --copy-path "$CB/src/copybooks" --source-format fixed > "$OUT/translate.log" 2>&1
fi
read -r _ linklen < <(perl -MJSON::PP -0e 'my $p = decode_json(<>)->{linkage_params}[0]; print "$p->{name} $p->{byte_length}\n"' < "$T/manifest.json")
# shellcheck disable=SC2046
clang -O1 -o "$R/replay" "$HERE/hybrid/replay.c" $(cob-config --cflags) $(cob-config --libs) 2> "$R/replay-build.log"
ncases=$(grep -cv '^\(#\|$\)' "$cases" || true)
REPLAY_TIMEOUT="${REPLAY_TIMEOUT:-300}"

run_replay() { # LIBDIR OUTFILE -> 0 ok, 124 timeout, other: failure
  local rc=0
  COB_LIBRARY_PATH="$1" run_bounded "$REPLAY_TIMEOUT" "$R/replay" "$MODULE" "$linklen" < "$cases" > "$2" 2> "$2.err" || rc=$?
  return $rc
}

run_replay "$CB/build/lib" "$R/native.out" || { echo "native replay failed (see $R/native.out.err)" >&2; exit 2; }
[ "$(wc -l < "$R/native.out")" -eq "$ncases" ] || { echo "native replay incomplete" >&2; exit 2; }

printf "label\tcases\texact\tdiffer\tstatus\tdiffering_cases\n" > "$R/summary.tsv"
for spec in "$@"; do
  label=${spec%%=*}; cand=${spec#*=}
  [ "$label" = "$spec" ] && label=$(basename "$cand" .java)
  status=ok
  if ! err=$("$HERE/hybrid/build-shim.sh" "$cand" "$R/build/$label"); then
    status=${err:-shim-build-failed}; : > "$R/$label.out"
  else
    rc=0; run_replay "$R/build/$label/lib" "$R/$label.out" || rc=$?
    [ "$rc" -eq 124 ] && status=timeout
    [ "$rc" -ne 0 ] && [ "$rc" -ne 124 ] && status=crashed
    [ "$status" = ok ] && [ "$(wc -l < "$R/$label.out")" -ne "$ncases" ] && status=crashed
  fi
  # compare case by case (by position; labels must line up)
  read -r exact differ list < <(paste "$R/native.out" "$R/$label.out" | awk -F'\t' '
    NF >= 6 { if ($1 != $4) { print "label mismatch", $1, $4 > "/dev/stderr"; exit 3 }
              if ($2 == $5 && $3 == $6) e++; else { d++; l = l (l ? "," : "") $1 } }
    END { print e + 0, d + 0, (l ? l : "-") }')
  printf "%s\t%s\t%s\t%s\t%s\t%s\n" "$label" "$ncases" "$exact" "$differ" "$status" "$list" | tee -a "$R/summary.tsv"
done
