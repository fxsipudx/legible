#!/bin/bash
# hybrid.sh CANDIDATE.java [LABEL] -> runs the grading EOD workload with MODULE replaced by a
# Java program and prints one TSV line:  label  eod_rc  shim_errors  eod_changed_sections
# CANDIDATE.java defines `public class CandidateProgram implements ProgramContract` (it may use
# Legible's CobolRuntime; use `stage0` as CANDIDATE to run Legible's own Stage-0 translation).
# The module's COBOL callers are unchanged: they CALL a C shim (shim.c) that runs the Java in a
# JVM inside the batch step; the Java's CALLs go back to the real COBOL callees.
# Needs a prepared $OUT (setup.sh: translate/, snap-base/). EOD_MODE=unseen uses the same day2/ye
# held-out workload as judge.sh; CONF=AUTO needs no module configuration file.
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
cand=$1; label=${2:-$(basename "$cand" .java)}
H="$OUT/hybrid/$label"; rm -rf "${H:?}"; mkdir -p "$H/src" "$H/classes"
T="$OUT/translate"
JAVA_BIN="$(dirname "${JAVAC:-/opt/homebrew/opt/openjdk/bin/javac}")"
JAVA_HOME_DIR="${LEGIBLE_JAVA_HOME:-$(cd "$JAVA_BIN/.." && pwd)/libexec/openjdk.jdk/Contents/Home}"
[ -f "$JAVA_HOME_DIR/include/jni.h" ] || JAVA_HOME_DIR="$(cd "$JAVA_BIN/.." && pwd)"

cp "$T/CobolRuntime.java" "$T/ProgramContract.java" "$HERE/hybrid/LegibleBridge.java" "$H/src/"
if [ "$cand" = stage0 ]; then
  sed 's/public class Stage0Program/public class CandidateProgram/' "$T/Stage0Program.java" > "$H/src/CandidateProgram.java"
else
  cp "$cand" "$H/src/CandidateProgram.java"
fi
"$JAVA_BIN/javac" -J-XX:-UsePerfData -nowarn -d "$H/classes" "$H/src"/*.java > "$H/javac.log" 2>&1 \
  || { printf "%s\tjavac-failed\t-\t-\n" "$label"; exit 0; }

# the module's USING parameter: name and length from Legible's manifest
read -r linkname linklen < <(perl -MJSON::PP -0e 'my $p = decode_json(<>)->{linkage_params}[0]; print "$p->{name} $p->{byte_length}\n"' < "$T/manifest.json")
# shellcheck disable=SC2046
clang -dynamiclib -O1 -o "$H/$MODULE.$MODULE_EXT" "$HERE/hybrid/shim.c" \
  -DPROG="$MODULE" -DLINKLEN="$linklen" -DLINKNAME="\"$linkname\"" -DCLASSPATH="\"$H/classes\"" \
  -I"$JAVA_HOME_DIR/include" -I"$JAVA_HOME_DIR/include/darwin" $(cob-config --cflags) \
  -L"$JAVA_HOME_DIR/lib/server" -ljvm -Wl,-rpath,"$JAVA_HOME_DIR/lib/server" $(cob-config --libs) 2> "$H/clang.log" \
  || { printf "%s\tshim-build-failed\t-\t-\n" "$label"; exit 0; }

make_lib "$H/lib" "$H/$MODULE.$MODULE_EXT"
rc=0; run_eod_eval "$H/lib" "$H" "$H/snap" || rc=$?
shim=$(cat "$H"/*.log "$H"/day2/*.log "$H"/ye/*.log "$H"/work/output/eod-*.log "$H"/day2/work/output/eod-*.log "$H"/ye/work/output/eod-*.log 2>/dev/null | grep -c 'legible-shim\|Exception' || true)
changed=$(diff -rq "$OUT/snap-base" "$H/snap" 2>&1 | sed -E 's#^Files .*/snap-base/([^ ]+) and .*#\1#; s#^Only in [^:]*: ##' | sort -u | paste -sd, - || true)
printf "%s\t%s\t%s\t%s\n" "$label" "$rc" "$shim" "${changed:-none}"
