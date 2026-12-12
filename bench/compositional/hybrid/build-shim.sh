#!/bin/bash
# build-shim.sh CANDIDATE.java|stage0 DIR -> DIR/lib: every built COBOL module, with $MODULE
# replaced by the C/JNI shim (shim.c) that runs CANDIDATE in a JVM. Prints nothing on success;
# on failure prints `javac-failed` or `shim-build-failed` and exits 3 (logs in DIR).
# Sourced settings: common.sh (MODULE, OUT with translate/ from setup.sh or replay.sh).
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
cand=$1; H=$2
rm -rf "${H:?}"; mkdir -p "$H/src" "$H/classes"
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
  || { echo javac-failed; exit 3; }

# the module's USING parameter: name and length from Legible's manifest
read -r linkname linklen < <(perl -MJSON::PP -0e 'my $p = decode_json(<>)->{linkage_params}[0]; print "$p->{name} $p->{byte_length}\n"' < "$T/manifest.json")
# shellcheck disable=SC2046
clang -dynamiclib -O1 -o "$H/$MODULE.$MODULE_EXT" "$HERE/hybrid/shim.c" \
  -DPROG="$MODULE" -DLINKLEN="$linklen" -DLINKNAME="\"$linkname\"" -DCLASSPATH="\"$H/classes\"" \
  -I"$JAVA_HOME_DIR/include" -I"$JAVA_HOME_DIR/include/darwin" $(cob-config --cflags) \
  -L"$JAVA_HOME_DIR/lib/server" -ljvm -Wl,-rpath,"$JAVA_HOME_DIR/lib/server" $(cob-config --libs) 2> "$H/clang.log" \
  || { echo shim-build-failed; exit 3; }

make_lib "$H/lib" "$H/$MODULE.$MODULE_EXT"
