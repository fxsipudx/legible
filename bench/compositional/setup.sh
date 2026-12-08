#!/bin/bash
# setup.sh -> builds everything judge.sh needs under $OUT for MODULE (default CTRRULE):
#   cage-mock/       isolated cage: stock HostEnv mock, stock fuzzer
#   cage-coupled/    coupled cage: module's upstream contract (+ FaithfulDateutil if CALLEE=DATEUTIL)
#   cage-sequential/ coupled cage + SEQUENCE mode + persistent WORKING-STORAGE oracle
#   recorded.txt     (RECORD_LEN modules) parameter blocks recorded at the module boundary in a real EOD
#   muts/            mechanical mutants (+ index.tsv), 000 = unmutated control
#   snap-base/       logical snapshot of a baseline EOD run (one file per section)
# Requires: release binary, ISAM-capable GnuCOBOL (cobc --info: indexed file handler != disabled),
# JDK, Berkeley DB db_dump. See README.md.
set -euo pipefail
. "$(cd "$(dirname "$0")" && pwd)/common.sh"
mkdir -p "$OUT"

(cd "$CB" && make build >/dev/null)

if [ -n "$RECORD_LEN" ]; then
  # Record the module's real inputs: a tracing build DISPLAYs the first RECORD_LEN linkage bytes
  # on entry; EOD step logs capture them.
  R="$OUT/record"; rm -rf "${R:?}"; mkdir -p "$R"
  perl -pe 'if ($p && !$d && /^       [0-9A-Z-]+\.\s*$/) { $_ .= "           DISPLAY \x27LGREC:\x27 '"$LINKAGE"'(1:'"$RECORD_LEN"') \x27|\x27\n"; $d = 1 } $p = 1 if /PROCEDURE DIVISION/' \
    "$MODULE_SRC" > "$R/$MODULE.cbl"
  cobc -m -fixed -I "$CB/src/copybooks" -o "$R/$MODULE.$MODULE_EXT" "$R/$MODULE.cbl" 2>/dev/null
  make_lib "$R/lib" "$R/$MODULE.$MODULE_EXT"
  run_eod "$R/root" "$R/lib" "$R/work" "$R/eod.log" || true
  grep -h '^LGREC:' "$R"/work/output/eod-*.log > "$OUT/recorded.txt"
  echo "recorded $(wc -l < "$OUT/recorded.txt" | tr -d ' ') calls ($(sort -u "$OUT/recorded.txt" | wc -l | tr -d ' ') distinct) at the $MODULE boundary" >&2
fi

if [ -n "${DOMAIN:-}" ]; then
  domain_spec > "$OUT/domain.txt"
  echo "domain contract: $(grep -vc '^#' "$OUT/domain.txt") field groups from reference data" >&2
fi

T="$OUT/translate"; rm -rf "${T:?}"
"$ROOT/target/release/legible" translate "$MODULE_SRC" --to java --out-dir "$T" \
  --copy-path "$CB/src/copybooks" --source-format fixed
for c in mock coupled; do
  d="$OUT/cage-$c"; rm -rf "${d:?}"; mkdir -p "$d"
  cp "$T"/*.java "$T/manifest.json" "$d"/
  harness_patch "$T/EquivalenceHarness.java" > "$d/EquivalenceHarness.java"
done
if [ "$CALLEE" = DATEUTIL ]; then
  cp "$HERE/FaithfulDateutil.java" "$OUT/cage-coupled/"
  perl -0pe 's{(trace\.add\("CALL:" \+ target \+ hex\);)}{$1\n    if ("DATEUTIL".equals(target) && args != null && args.length == 1) { FaithfulDateutil.call(args[0], this); return; }} or die' \
    "$T/ProgramContract.java" > "$OUT/cage-coupled/ProgramContract.java"
fi

S="$OUT/cage-sequential"; rm -rf "${S:?}"; cp -R "$OUT/cage-coupled" "$S"
perl "$HERE/patch-sequence.pl" "$OUT/cage-coupled/EquivalenceHarness.java" > "$S/EquivalenceHarness.java"
perl "$HERE/persist-storage.pl" "$T/Stage0Program.java" > "$S/Stage0Program.java"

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
