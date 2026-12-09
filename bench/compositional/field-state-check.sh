#!/bin/bash
# field-state-check.sh -> checks that the sequential cage sees Java instance state in a candidate.
# Needs a prepared $OUT (run setup.sh first, default MODULE=PAYLIMIT). Builds two hand-written
# candidates that delegate to the oracle and keep a Java field:
#   leaky: corrupts the last linkage byte from the second call on (must be caught)
#   valid: only counts calls (must pass)
# Before patch-sequence.pl kept one candidate instance per sequence, the leaky candidate passed
# every run, because a new instance (with a fresh field) was created for every call.
set -eu
. "$(cd "$(dirname "$0")" && pwd)/common.sh"
JAVA_ARGS=()
[ -n "${JAVAC:-}" ] && JAVA_ARGS+=(--javac "$JAVAC")
[ -n "${JAVA:-}" ] && JAVA_ARGS+=(--java "$JAVA")
for kind in leaky valid; do
  d="$OUT/field-$kind"; rm -rf "${d:?}"; cp -R "$OUT/cage-sequential" "$d"; rm -rf "$d/classes"
  if [ "$kind" = leaky ]; then
    body="calls++; if (calls > 1) { byte[] p = ctx.linkage.get(\"$LINKAGE\"); p[p.length - 1] = (byte) (p[p.length - 1] ^ 1); }"
  else
    body="calls++;"
  fi
  cat > "$d/CandidateProgram.java" <<JAVA
public class CandidateProgram implements ProgramContract {
  private int calls; // Java instance state, as an idiomatic rewrite might keep it
  @Override public void execute(ProgramContext ctx) {
    new Stage0Program().execute(ctx);
    $body
  }
}
JAVA
  # shellcheck disable=SC2086
  r=$(cd "$ROOT" && env $COUPLED_ENV SEQUENCE="${SEQUENCE_LEN:-4}" target/release/legible verify-java --dir "$d" \
    --runs 2000 --seed 1 --concise "${JAVA_ARGS[@]}" 2>&1 | grep -o 'status=[a-z]*\( runs=[0-9]*\)\?\( run=[0-9]*\)\?\( seed=[0-9]*\)\?\( call=[0-9]*\)\?' | head -1)
  printf "%s\t%s\n" "$kind" "$r"
done
