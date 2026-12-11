#!/bin/bash
# compare.sh MODULE LINKAGE RESULTS-DIR CALLEE(yes|no) "R D B S" -> per mutant:
#   id  old_coupled  new_coupled  old_sequential  new_sequential
# old = caec60a binary + Perl contract patches (env-gated); new = native verify-java flags.
# Produced glderive.tsv, paylimit.tsv and ctrrule.tsv here:
#   compare.sh GLDERIVE GL-DERIVE-PARMS 2026-12-08-glderive-domain no "R D"
#   compare.sh PAYLIMIT PAY-LIMIT-PARMS 2026-12-09-paylimit-search yes "R D B S"
#   compare.sh CTRRULE  CTR-RULE-PARMS  2026-12-09-ctrrule-generic yes "R D B S"
# Needs: WORK (scratch dir) holding a worktree of caec60a at $WORK/old, built with
# cargo build --release (git worktree add --detach "$WORK/old" caec60a); the toolchain
# environment from AGENTS.md. Pre-hex GLDERIVE recordings are converted to hex first.
set -u
S="${WORK:?set WORK to a scratch directory}"
L="$(cd "$(dirname "$0")/../../../.." && pwd)"
CB="$L/corpora/core-banking"; P="$S/old/bench/compositional"
OLDB="$S/old/target/release/legible"; NEWB="$L/target/release/legible"
MODULE=$1 LINKAGE=$2 RES="$L/bench/compositional/results/$3" CALLEE=$4 CONTRACTS=$5
W="$S/cmp/$MODULE"; rm -rf "$W"; mkdir -p "$W"
src=$(ls "$CB"/src/cobol/{rules,common}/$MODULE.cbl 2>/dev/null | head -1)
for f in recorded.txt domain.txt; do [ -f "$RES/$f" ] && cp "$RES/$f" "$W/$f"; done
# pre-hex recordings (2026-12-08) hold the DISPLAY text itself: convert to the hex format
grep -q "^LGREC:[0-9A-F]*|\s*$" "$W/recorded.txt" 2>/dev/null || perl -i -ne 'print "LGREC:" . uc(unpack("H*", $1)) . "|\n" if /^LGREC:(.*)\|\s*$/' "$W/recorded.txt" 2>/dev/null
perl "$L/bench/compositional/mutgen.pl" "$src" "$W/muts" >/dev/null; cp "$src" "$W/muts/000.cbl"
xl() { "$1" translate "$2" --to java --out-dir "$3" --copy-path "$CB/src/copybooks" --source-format fixed >/dev/null; }
xl "$OLDB" "$src" "$W/old-tr"; xl "$NEWB" "$src" "$W/new-tr"
cmp -s "$W/old-tr/Stage0Program.java" "$W/new-tr/Stage0Program.java" || { echo "Stage0Program differs between binaries" >&2; exit 1; }

# old coupled template: Perl patch chain, as modules/*.conf harness_patch did
O="$W/old-coupled"; mkdir -p "$O"; cp "$W/old-tr"/*.java "$W/old-tr/manifest.json" "$O"/
h=$(cat "$W/old-tr/EquivalenceHarness.java")
for c in $CONTRACTS; do
  case $c in
    R) h=$(printf '%s\n' "$h" | perl "$P/patch-recorded-contract.pl" "$LINKAGE" "$W/recorded.txt") ;;
    D) h=$(printf '%s\n' "$h" | perl "$P/patch-domain-contract.pl" "$LINKAGE" "$W/domain.txt") ;;
    B) h=$(printf '%s\n' "$h" | perl "$P/patch-boundary-contract.pl" "$LINKAGE") ;;
    S) h=$(printf '%s\n' "$h" | perl "$P/patch-search-contract.pl" "$LINKAGE") ;;
  esac
done
printf '%s\n' "$h" > "$O/EquivalenceHarness.java"
NEWFLAGS=()
for c in $CONTRACTS; do
  case $c in
    R) NEWFLAGS+=(--recorded "$W/recorded.txt") ;; D) NEWFLAGS+=(--domain "$W/domain.txt") ;;
    B) NEWFLAGS+=(--boundary) ;; S) NEWFLAGS+=(--search) ;;
  esac
done
OLDENV="RECORDED_CONTRACT=1 DOMAIN_CONTRACT=1 BOUNDARY_CONTRACT=1 SEARCH_CONTRACT=1"
if [ "$CALLEE" = yes ]; then
  xl "$OLDB" "$CB/src/cobol/common/DATEUTIL.cbl" "$W/old-callee"
  xl "$NEWB" "$CB/src/cobol/common/DATEUTIL.cbl" "$W/new-callee"
  sed "s/public class Stage0Program/public class CalleeDATEUTIL/" "$W/old-callee/Stage0Program.java" > "$O/CalleeDATEUTIL.java"
  perl -0pe '
    s{(trace\.add\("CALL:" \+ target \+ hex\);)}{$1\n    if ("DATEUTIL".equals(target) && args != null && args.length == 1) {\n      if (calleeCtx == null) calleeCtx = new ProgramContext();\n      calleeCtx.linkage.clear();\n      calleeCtx.linkage.put("DATE-PARMS", args[0]);\n      calleeCtx.env = this;\n      new CalleeDATEUTIL().execute(calleeCtx);\n      return;\n    }} or die "route";
    s{(class HostEnv \{\n)}{$1  private ProgramContext calleeCtx;\n} or die "field";
  ' "$W/old-tr/ProgramContract.java" > "$O/ProgramContract.java"
  NEWFLAGS+=(--callee "$W/new-callee")
fi
Q="$W/old-sequential"; cp -R "$O" "$Q"
perl "$P/patch-sequence.pl" "$O/EquivalenceHarness.java" > "$Q/EquivalenceHarness.java"

status() { grep -o 'status=[a-z]*\( runs=[0-9]*\)\?\( run=[0-9]*\)\?\( seed=[0-9]*\)\?\( call=[0-9]*\)\?\( contract[^:]*\)\?' | head -1; }
one() {
  id=$1; M="$W/m/$id"; mkdir -p "$M"
  xl "$NEWB" "$W/muts/$id.cbl" "$M/tr" 2>/dev/null
  cand() { mkdir -p "$1"; cp "$2"/*.java "$1"/; cp "$2/manifest.json" "$1"/ 2>/dev/null
           sed 's/public class Stage0Program/public class CandidateProgram/' "$M/tr/Stage0Program.java" > "$1/CandidateProgram.java"; }
  cand "$M/oc" "$O"; cand "$M/os" "$Q"; cand "$M/nc" "$W/new-tr"; cand "$M/ns" "$W/new-tr"
  # shellcheck disable=SC2086
  oc=$(env $OLDENV "$OLDB" verify-java --dir "$M/oc" --runs 2000 --seed 1 --concise 2>&1 | status)
  # shellcheck disable=SC2086
  os=$(env $OLDENV SEQUENCE=4 "$OLDB" verify-java --dir "$M/os" --runs 2000 --seed 1 --concise 2>&1 | status)
  nc=$("$NEWB" verify-java --dir "$M/nc" --runs 2000 --seed 1 --concise "${NEWFLAGS[@]}" 2>&1 | status)
  ns=$("$NEWB" verify-java --dir "$M/ns" --runs 2000 --seed 1 --concise "${NEWFLAGS[@]}" --sequence 4 2>&1 | status)
  printf "%s\t%s\t%s\t%s\t%s\n" "$id" "$oc" "$nc" "$os" "$ns"
}
export -f one xl; export W O Q OLDB NEWB OLDENV CB
export NEWFLAGS_STR="${NEWFLAGS[*]}"
ls "$W/muts" | grep -o '^[0-9]*' | sort -u | xargs -P "${JOBS:-6}" -I{} bash -c 'NEWFLAGS=($NEWFLAGS_STR); status() { grep -o "status=[a-z]*\( runs=[0-9]*\)\?\( run=[0-9]*\)\?\( seed=[0-9]*\)\?\( call=[0-9]*\)\?\( contract[^:]*\)\?" | head -1; }; export -f status; one {}' | sort
