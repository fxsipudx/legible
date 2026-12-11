#!/bin/bash
# setup.sh -> builds everything judge.sh needs under $OUT for MODULE (default CTRRULE):
#   cage-mock/       isolated cage: Legible's translation as is (stock HostEnv mock, stock fuzzer)
#   cage-coupled/    the same, plus the hand-tuned CTRRULE.conf patches if the module has them;
#                    judge.sh runs it with the module's contracts (CONTRACT_ARGS), and again with
#                    --sequence for the sequential cage
#   callee/ or callees/  translated callee(s), for verify-java --callee
#   domain.txt       field groups resolved automatically or from modules/<CONF>.domain
#   recorded.txt     parameter blocks recorded at the module boundary in a real Seed-Day-1 EOD
#   muts/            mechanical mutants (+ index.tsv), 000 = unmutated control
#   snap-base/       logical snapshot(s) of the baseline grading workload
# CONF=AUTO derives linkage, record length, unit test, callees and domain from manifest/corpus
# with no per-module .conf or .domain file. EOD_MODE=unseen grades on day2 and year-end inputs;
# recording remains strictly on standard Seed Day 1 (2026-09-30).
set -euo pipefail
. "$(cd "$(dirname "$0")" && pwd)/common.sh"
mkdir -p "$OUT"

(cd "$CB" && make build >/dev/null)

# Translate first: the manifest's layout drives the record length, callees and the domain contract.
T="$OUT/translate"; rm -rf "${T:?}"
"$ROOT/target/release/legible" translate "$MODULE_SRC" --to java --out-dir "$T" \
  --copy-path "$CB/src/copybooks" --source-format fixed
auto_configure
if [ -n "${RECORD_THROUGH:-}" ]; then
  # record the linkage prefix up to and including RECORD_THROUGH, resolved by name
  RECORD_LEN=$(perl "$HERE/derive-domain.pl" --record-end "$T/manifest.json" "$RECORD_THROUGH")
fi

if [ -n "$RECORD_LEN" ]; then
  # Record the module's real Seed-Day-1 inputs: a tracing build DISPLAYs the first RECORD_LEN
  # linkage bytes in hex (FUNCTION HEX-OF, so COMP-3 and binary fields survive) on entry.
  # The generated statements stay in fixed-format columns 12..72 without continuation warnings:
  # newlines are ordinary COBOL whitespace, and even a maximum-length data name fits.
  R="$OUT/record"; rm -rf "${R:?}"; mkdir -p "$R"
  perl -pe 'if ($p && !$d && /^       [0-9A-Z-]+\.\s*$/) { $_ .= "           DISPLAY \x27LGREC:\x27\n           FUNCTION HEX-OF\n           ('"$LINKAGE"'\n           (1:'"$RECORD_LEN"'))\n           \x27|\x27\n"; $d = 1 } $p = 1 if /PROCEDURE DIVISION/' \
    "$MODULE_SRC" > "$R/$MODULE.cbl"
  cobc -m -fixed -I "$CB/src/copybooks" -o "$R/$MODULE.$MODULE_EXT" "$R/$MODULE.cbl" 2>"$R/cobc.log" \
    || { cat "$R/cobc.log" >&2; exit 1; }
  make_lib "$R/lib" "$R/$MODULE.$MODULE_EXT"
  # Even in EOD_MODE=unseen this is deliberately the standard Seed Day 1 workload only.
  run_eod "$R/root" "$R/lib" "$R/work" "$R/eod.log" || true
  if grep -h '^LGREC:' "$R"/work/output/eod-*.log > "$OUT/recorded.txt" 2>/dev/null; then :; else : > "$OUT/recorded.txt"; fi
  if [ -s "$OUT/recorded.txt" ]; then
    echo "recorded $(wc -l < "$OUT/recorded.txt" | tr -d ' ') calls ($(sort -u "$OUT/recorded.txt" | wc -l | tr -d ' ') distinct) at the $MODULE boundary" >&2
  else
    echo "recorded 0 calls at the $MODULE boundary; recorded contract will be omitted" >&2
  fi
fi

if [ "$AUTO_CONF" = 1 ]; then
  perl "$HERE/auto-domain.pl" "$T/manifest.json" "$CB" "$MODULE" > "$OUT/domain.txt"
elif [ -n "${DOMAIN_SPEC:-}" ]; then
  # field groups named in modules/<CONF>.domain, resolved against the manifest
  perl "$HERE/derive-domain.pl" "$T/manifest.json" "$HERE/$DOMAIN_SPEC" "$CB" > "$OUT/domain.txt"
elif [ -n "${DOMAIN:-}" ]; then
  domain_spec > "$OUT/domain.txt"
fi
if [ -s "$OUT/domain.txt" ]; then
  echo "domain contract: $(grep -vc '^#' "$OUT/domain.txt") field groups from reference data" >&2
else
  echo "domain contract: no automatically derivable groups; domain will be omitted" >&2
fi

for c in mock coupled; do
  d="$OUT/cage-$c"; rm -rf "${d:?}"; mkdir -p "$d"
  cp "$T"/*.java "$T/manifest.json" "$d"/
done
# hand-tuned contracts (CTRRULE.conf only): Perl patches of the generated harness
if declare -F harness_patch >/dev/null; then
  harness_patch "$T/EquivalenceHarness.java" > "$OUT/cage-coupled/EquivalenceHarness.java"
fi
if [ "$AUTO_CONF" = 1 ]; then
  mkdir -p "$OUT/callees"
  if ((${#AUTO_CALLEES[@]})); then
    for callee in "${AUTO_CALLEES[@]}"; do
      rel=$(callee_source "$callee") || continue
      C="$OUT/callees/$callee"; rm -rf "${C:?}"
      "$ROOT/target/release/legible" translate "$CB/src/cobol/$rel" --to java --out-dir "$C" \
        --copy-path "$CB/src/copybooks" --source-format fixed >&2
    done
  fi
elif [ "$CALLEE" = DATEUTIL ] && [ "${CALLEE_MODE:-faithful}" = faithful ]; then
  # hand-written callee contract (VALD, ADDD, DIFF), verified against cobc
  cp "$HERE/FaithfulDateutil.java" "$OUT/cage-coupled/"
  perl -0pe 's{(trace\.add\("CALL:" \+ target \+ hex\);)}{$1\n    if ("DATEUTIL".equals(target) && args != null && args.length == 1) { FaithfulDateutil.call(args[0], this); return; }} or die' \
    "$T/ProgramContract.java" > "$OUT/cage-coupled/ProgramContract.java"
elif [ -n "$CALLEE" ] && [ "${CALLEE_MODE:-faithful}" = translated ]; then
  # callee coupled through Legible's own Stage-0 translation of it (verify-java --callee): one
  # persistent context per callee, so its WORKING-STORAGE lives for the run unit
  C="$OUT/callee"; rm -rf "${C:?}"
  "$ROOT/target/release/legible" translate "$CB/src/cobol/$CALLEE_SRC" --to java --out-dir "$C" \
    --copy-path "$CB/src/copybooks" --source-format fixed >&2
fi
# Rebuild contract arguments now that recorded.txt, domain.txt and callee translations exist.
build_contract_args

rm -rf "${OUT:?}/muts"; perl "$HERE/mutgen.pl" "$MODULE_SRC" "$OUT/muts"
cp "$MODULE_SRC" "$OUT/muts/000.cbl"

if [ "$EOD_MODE" = unseen ]; then
  ensure_unseen_inputs
  B1="$OUT/baseline-eval1"; B2="$OUT/baseline-eval2"; rm -rf "${B1:?}" "${B2:?}"
  run_eod_eval "$CB/build/lib" "$B1" "$OUT/snap-base" || true
  run_eod_eval "$CB/build/lib" "$B2" "$OUT/snap-base2" || true
else
  W="$OUT/baseline"; rm -rf "${W:?}"
  run_eod_eval "$CB/build/lib" "$W" "$OUT/snap-base" || true
  # determinism check: a second baseline run must give an identical snapshot
  W2="$OUT/baseline2"; rm -rf "${W2:?}"
  run_eod_eval "$CB/build/lib" "$W2" "$OUT/snap-base2" || true
fi
diff -rq "$OUT/snap-base" "$OUT/snap-base2" >&2 && echo "baseline deterministic: $(ls "$OUT/snap-base" | wc -l | tr -d ' ') sections" \
  || { echo "baseline NOT deterministic; fix masking in snap.sh or the unseen workload" >&2; exit 1; }
echo "setup ok ($MODULE): $(ls "$OUT"/muts/*.cbl | wc -l | tr -d ' ') sources (incl. control 000) in $OUT/muts"
