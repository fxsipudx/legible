#!/bin/bash
# setup.sh -> builds everything judge.sh needs under $OUT for MODULE (default CTRRULE):
#   cage-mock/       isolated cage: stock HostEnv mock, stock fuzzer
#   cage-coupled/    coupled cage: module's upstream contract (+ FaithfulDateutil if CALLEE=DATEUTIL)
#   cage-sequential/ coupled cage + SEQUENCE mode + persistent WORKING-STORAGE oracle
#   recorded.txt     (RECORD_THROUGH / RECORD_LEN modules) parameter blocks recorded at the module boundary in a real EOD
#   muts/            mechanical mutants (+ index.tsv), 000 = unmutated control
#   snap-base/       logical snapshot of a baseline EOD run (one file per section)
# Requires: release binary, ISAM-capable GnuCOBOL (cobc --info: indexed file handler != disabled),
# JDK, Berkeley DB db_dump. See README.md.
set -euo pipefail
. "$(cd "$(dirname "$0")" && pwd)/common.sh"
mkdir -p "$OUT"

(cd "$CB" && make build >/dev/null)

# Translate first: the manifest's layout drives the record length and the domain contract.
T="$OUT/translate"; rm -rf "${T:?}"
"$ROOT/target/release/legible" translate "$MODULE_SRC" --to java --out-dir "$T" \
  --copy-path "$CB/src/copybooks" --source-format fixed
if [ -n "${RECORD_THROUGH:-}" ]; then
  # record the linkage prefix up to and including RECORD_THROUGH, resolved by name
  RECORD_LEN=$(perl "$HERE/derive-domain.pl" --record-end "$T/manifest.json" "$RECORD_THROUGH")
fi

if [ -n "$RECORD_LEN" ]; then
  # Record the module's real inputs: a tracing build DISPLAYs the first RECORD_LEN linkage bytes
  # in hex (FUNCTION HEX-OF, so COMP-3 and binary fields survive) on entry; EOD step logs capture them.
  R="$OUT/record"; rm -rf "${R:?}"; mkdir -p "$R"
  perl -pe 'if ($p && !$d && /^       [0-9A-Z-]+\.\s*$/) { $_ .= "           DISPLAY \x27LGREC:\x27\n               FUNCTION HEX-OF('"$LINKAGE"'(1:'"$RECORD_LEN"')) \x27|\x27\n"; $d = 1 } $p = 1 if /PROCEDURE DIVISION/' \
    "$MODULE_SRC" > "$R/$MODULE.cbl"
  cobc -m -fixed -I "$CB/src/copybooks" -o "$R/$MODULE.$MODULE_EXT" "$R/$MODULE.cbl" 2>/dev/null
  make_lib "$R/lib" "$R/$MODULE.$MODULE_EXT"
  run_eod "$R/root" "$R/lib" "$R/work" "$R/eod.log" || true
  grep -h '^LGREC:' "$R"/work/output/eod-*.log > "$OUT/recorded.txt"
  echo "recorded $(wc -l < "$OUT/recorded.txt" | tr -d ' ') calls ($(sort -u "$OUT/recorded.txt" | wc -l | tr -d ' ') distinct) at the $MODULE boundary" >&2
fi

if [ -n "${DOMAIN_SPEC:-}" ]; then
  # field groups named in modules/<CONF>.domain, resolved against the manifest
  perl "$HERE/derive-domain.pl" "$T/manifest.json" "$HERE/$DOMAIN_SPEC" "$CB" > "$OUT/domain.txt"
elif [ -n "${DOMAIN:-}" ]; then
  domain_spec > "$OUT/domain.txt"
fi
if [ -s "$OUT/domain.txt" ]; then
  echo "domain contract: $(grep -vc '^#' "$OUT/domain.txt") field groups from reference data" >&2
fi

for c in mock coupled; do
  d="$OUT/cage-$c"; rm -rf "${d:?}"; mkdir -p "$d"
  cp "$T"/*.java "$T/manifest.json" "$d"/
  harness_patch "$T/EquivalenceHarness.java" > "$d/EquivalenceHarness.java"
done
if [ "$CALLEE" = DATEUTIL ] && [ "${CALLEE_MODE:-faithful}" = faithful ]; then
  # hand-written callee contract (VALD, ADDD, DIFF), verified against cobc
  cp "$HERE/FaithfulDateutil.java" "$OUT/cage-coupled/"
  perl -0pe 's{(trace\.add\("CALL:" \+ target \+ hex\);)}{$1\n    if ("DATEUTIL".equals(target) && args != null && args.length == 1) { FaithfulDateutil.call(args[0], this); return; }} or die' \
    "$T/ProgramContract.java" > "$OUT/cage-coupled/ProgramContract.java"
elif [ -n "$CALLEE" ] && [ "${CALLEE_MODE:-faithful}" = translated ]; then
  # callee coupled through Legible's own Stage-0 translation of it; one persistent context
  # per callee, so its WORKING-STORAGE lives for the run unit like a dynamically CALLed module
  C="$OUT/callee"; rm -rf "${C:?}"
  "$ROOT/target/release/legible" translate "$CB/src/cobol/$CALLEE_SRC" --to java --out-dir "$C" \
    --copy-path "$CB/src/copybooks" --source-format fixed >&2
  cls="Callee${CALLEE//-/_}"
  sed "s/public class Stage0Program/public class $cls/" "$C/Stage0Program.java" > "$OUT/cage-coupled/$cls.java"
  CALLEE="$CALLEE" CALLEE_LINKAGE="$CALLEE_LINKAGE" CLS="$cls" perl -0pe '
    my ($n, $l, $c) = @ENV{qw(CALLEE CALLEE_LINKAGE CLS)};
    s{(trace\.add\("CALL:" \+ target \+ hex\);)}{$1\n    if ("$n".equals(target) && args != null && args.length == 1) {\n      if (calleeCtx == null) calleeCtx = new ProgramContext();\n      calleeCtx.linkage.clear();\n      calleeCtx.linkage.put("$l", args[0]);\n      calleeCtx.env = this;\n      new $c().execute(calleeCtx);\n      return;\n    }} or die "route";
    s{(class HostEnv \{\n)}{$1  private ProgramContext calleeCtx;\n} or die "field";
  ' "$T/ProgramContract.java" > "$OUT/cage-coupled/ProgramContract.java"
fi

S="$OUT/cage-sequential"; rm -rf "${S:?}"; cp -R "$OUT/cage-coupled" "$S"
perl "$HERE/patch-sequence.pl" "$OUT/cage-coupled/EquivalenceHarness.java" > "$S/EquivalenceHarness.java"

rm -rf "${OUT:?}/muts"; perl "$HERE/mutgen.pl" "$MODULE_SRC" "$OUT/muts"
cp "$MODULE_SRC" "$OUT/muts/000.cbl"

W="$OUT/baseline"; rm -rf "${W:?}"
( export CB_WORK="$W"; "$CB/scripts/init-data.sh" >/dev/null 2>&1; "$CB/scripts/run-eod.sh" >/dev/null 2>&1 || true )
"$HERE/snap.sh" "$W" "$OUT/snap-base"
# determinism check: a second baseline run must give an identical snapshot
W2="$OUT/baseline2"; rm -rf "${W2:?}"
( export CB_WORK="$W2"; "$CB/scripts/init-data.sh" >/dev/null 2>&1; "$CB/scripts/run-eod.sh" >/dev/null 2>&1 || true )
"$HERE/snap.sh" "$W2" "$OUT/snap-base2"
diff -rq "$OUT/snap-base" "$OUT/snap-base2" >&2 && echo "baseline deterministic: $(ls "$OUT/snap-base" | wc -l | tr -d ' ') sections" \
  || { echo "baseline NOT deterministic; fix masking in snap.sh" >&2; exit 1; }
echo "setup ok ($MODULE): $(ls "$OUT"/muts/*.cbl | wc -l | tr -d ' ') sources (incl. control 000) in $OUT/muts"
