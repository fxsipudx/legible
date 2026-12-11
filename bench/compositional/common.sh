# common.sh - sourced by setup.sh and judge.sh.
# MODULE (default CTRRULE) selects bench/compositional/modules/$MODULE.conf.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
CB="$ROOT/corpora/core-banking"
MODULE="${MODULE:-CTRRULE}"
OUT="${OUT:-/tmp/legible-compositional/$MODULE}"
CALLEE=""; CALLEE_MODE=""; CALLEE_SRC=""; CALLEE_LINKAGE=""; RECORD_LEN=""; RECORD_THROUGH=""; DOMAIN=""; DOMAIN_SPEC=""
# shellcheck source=/dev/null
CONF="${CONF:-$MODULE}"
. "$HERE/modules/$CONF.conf"
MODULE_SRC=""
for d in rules common; do [ -f "$CB/src/cobol/$d/$MODULE.cbl" ] && MODULE_SRC="$CB/src/cobol/$d/$MODULE.cbl" && break; done
[ -n "$MODULE_SRC" ] || { echo "no source for $MODULE" >&2; exit 2; }
MODULE_EXT=$(cobc --info | awk -F: '/COB_MODULE_EXT/{gsub(/ /,"",$2); print $2}')

# make_lib DIR DYLIB: DIR holds every built module, with $MODULE replaced by DYLIB.
make_lib() {
  mkdir -p "$1"
  for f in "$CB"/build/lib/*; do [ "$(basename "$f")" = "$MODULE.$MODULE_EXT" ] || ln -s "$f" "$1/"; done
  cp "$2" "$1/$MODULE.$MODULE_EXT"
}

# run_eod ROOTDIR LIBDIR WORKDIR LOG: full EOD from a shadow CB_ROOT whose build/lib is LIBDIR.
run_eod() {
  local r=$1; mkdir -p "$r/build"
  for x in "$CB"/*; do [ "$(basename "$x")" = build ] || ln -s "$x" "$r/"; done
  ln -s "$CB/build/bin" "$r/build/bin"; ln -s "$2" "$r/build/lib"
  ( export CB_ROOT="$r" CB_WORK="$3"
    "$CB/scripts/init-data.sh" > /dev/null 2>&1
    "$CB/scripts/run-eod.sh" > "$4" 2>&1 )
}

# CONTRACT_ARGS: legible verify-java options for the coupled and sequential cages, from the
# module's CONTRACTS (any of: recorded domain boundary search) and its translated callee.
CONTRACT_ARGS=(--linkage "$LINKAGE")
for c in ${CONTRACTS:-}; do
  case $c in
    recorded) CONTRACT_ARGS+=(--recorded "$OUT/recorded.txt") ;;
    domain) CONTRACT_ARGS+=(--domain "$OUT/domain.txt") ;;
    boundary | search) CONTRACT_ARGS+=("--$c") ;;
    *) echo "unknown contract $c in CONTRACTS" >&2; exit 2 ;;
  esac
done
if [ -n "$CALLEE" ] && [ "${CALLEE_MODE:-faithful}" = translated ]; then CONTRACT_ARGS+=(--callee "$OUT/callee"); fi
