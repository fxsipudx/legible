#!/bin/bash
# setup.sh -> builds everything judge.sh needs under $OUT:
#   cage-mock/      isolated cage (stock HostEnv mock) for CTRRULE
#   cage-faithful/  coupled cage: CALL 'DATEUTIL' routed to FaithfulDateutil
#   cage-sequential/ coupled cage + SEQUENCE mode + persistent WORKING-STORAGE oracle
#   (all harnesses honour DATE_CONTRACT / AMOUNT_CONTRACT env vars)
#   muts/           mechanical CTRRULE mutants (+ index.tsv), 000 = unmutated control
#   snap-base/      logical snapshot of a baseline EOD run (one file per section)
# Requires: release binary, ISAM-capable GnuCOBOL (cobc --info: indexed file handler != disabled),
# JDK, Berkeley DB db_dump. See README.md.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
CB="$ROOT/corpora/core-banking"; OUT="${OUT:-/tmp/legible-compositional}"
mkdir -p "$OUT"

(cd "$CB" && make build >/dev/null)

T="$OUT/ctr-translate"; rm -rf "${T:?}"
"$ROOT/target/release/legible" translate "$CB/src/cobol/rules/CTRRULE.cbl" --to java --out-dir "$T" \
  --copy-path "$CB/src/copybooks" --source-format fixed
for c in mock faithful; do
  d="$OUT/cage-$c"; rm -rf "${d:?}"; mkdir -p "$d"
  cp "$T"/*.java "$T/manifest.json" "$d"/
  perl "$HERE/patch-date-contract.pl" "$T/EquivalenceHarness.java" | perl "$HERE/patch-amount-contract.pl" > "$d/EquivalenceHarness.java"
done
cp "$HERE/FaithfulDateutil.java" "$OUT/cage-faithful/"
perl -0pe 's{(trace\.add\("CALL:" \+ target \+ hex\);)}{$1\n    if ("DATEUTIL".equals(target) && args != null && args.length == 1) { FaithfulDateutil.call(args[0], this); return; }} or die' \
  "$T/ProgramContract.java" > "$OUT/cage-faithful/ProgramContract.java"

S="$OUT/cage-sequential"; rm -rf "${S:?}"; cp -R "$OUT/cage-faithful" "$S"
perl "$HERE/patch-sequence.pl" "$OUT/cage-faithful/EquivalenceHarness.java" > "$S/EquivalenceHarness.java"
perl "$HERE/persist-storage.pl" "$T/Stage0Program.java" > "$S/Stage0Program.java"

rm -rf "${OUT:?}/muts"; perl "$HERE/mutgen.pl" "$CB/src/cobol/rules/CTRRULE.cbl" "$OUT/muts"
cp "$CB/src/cobol/rules/CTRRULE.cbl" "$OUT/muts/000.cbl"

W="$OUT/baseline"; rm -rf "${W:?}"
( export CB_WORK="$W"; "$CB/scripts/init-data.sh" >/dev/null 2>&1; "$CB/scripts/run-eod.sh" >/dev/null 2>&1 || true )
"$HERE/snap.sh" "$W" "$OUT/snap-base"
# determinism check: a second baseline run must give an identical snapshot
W2="$OUT/baseline2"; rm -rf "${W2:?}"
( export CB_WORK="$W2"; "$CB/scripts/init-data.sh" >/dev/null 2>&1; "$CB/scripts/run-eod.sh" >/dev/null 2>&1 || true )
"$HERE/snap.sh" "$W2" "$OUT/snap-base2"
diff -rq "$OUT/snap-base" "$OUT/snap-base2" >&2 && echo "baseline deterministic: $(ls "$OUT/snap-base" | wc -l | tr -d ' ') sections" \
  || { echo "baseline NOT deterministic; fix masking in snap.sh" >&2; exit 1; }
echo "setup ok: $(ls "$OUT"/muts/*.cbl | wc -l | tr -d ' ') sources (incl. control 000) in $OUT/muts"
