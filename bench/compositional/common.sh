# common.sh - sourced by setup.sh, judge.sh and hybrid/hybrid.sh.
# MODULE (default CTRRULE) selects bench/compositional/modules/$MODULE.conf, unless CONF=AUTO.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
CB="$ROOT/corpora/core-banking"
MODULE="${MODULE:-CTRRULE}"
OUT="${OUT:-/tmp/legible-compositional/$MODULE}"
EOD_MODE="${EOD_MODE:-day1}"
case "$EOD_MODE" in day1 | unseen) ;; *) echo "EOD_MODE must be day1 or unseen" >&2; exit 2 ;; esac
CALLEE=""; CALLEE_MODE=""; CALLEE_SRC=""; CALLEE_LINKAGE=""; RECORD_LEN=""; RECORD_THROUGH=""; DOMAIN=""; DOMAIN_SPEC=""
UT=""; LINKAGE=""; CONTRACTS=""
CONF="${CONF:-$MODULE}"
AUTO_CONF=0
AUTO_CALLEES=()
if [ "$CONF" = AUTO ]; then
  AUTO_CONF=1
  CONTRACTS="${CONTRACTS:-recorded domain boundary search}"
else
  # shellcheck source=/dev/null
  . "$HERE/modules/$CONF.conf"
fi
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

# prepare_shadow ROOT LIBDIR [SEED-DIR [INPUT-DIR]]: a shadow CB_ROOT whose build/lib is LIBDIR.
# The data seed/input directories can be replaced without modifying the corpus checkout.
prepare_shadow() {
  local r=$1 lib=$2 seeddir=${3:-} inputdir=${4:-} base
  mkdir -p "$r/build" "$r/data"
  for x in "$CB"/*; do
    base=$(basename "$x")
    case "$base" in build | data) continue ;; esac
    ln -sfn "$x" "$r/$base"
  done
  ln -sfn "$CB/build/bin" "$r/build/bin"
  ln -sfn "$lib" "$r/build/lib"
  if [ -n "$seeddir" ]; then ln -sfn "$seeddir" "$r/data/seed"; else ln -sfn "$CB/data/seed" "$r/data/seed"; fi
  if [ -n "$inputdir" ]; then ln -sfn "$inputdir" "$r/data/input"; else ln -sfn "$CB/data/input" "$r/data/input"; fi
}

swap_lib() { # ROOT LIBDIR: replace the shadow root's library symlink
  rm -f "$1/build/lib"
  ln -s "$2" "$1/build/lib"
}

swap_input() { # ROOT INPUT-DIR: replace the shadow root's daily input directory
  rm -f "$1/data/input"
  ln -s "$2" "$1/data/input"
}

LEGIBLE_INIT_TIMEOUT="${LEGIBLE_INIT_TIMEOUT:-30}"
LEGIBLE_EOD_TIMEOUT="${LEGIBLE_EOD_TIMEOUT:-45}"
LEGIBLE_UT_TIMEOUT="${LEGIBLE_UT_TIMEOUT:-15}"
LEGIBLE_VERIFY_TIMEOUT_MS="${LEGIBLE_VERIFY_TIMEOUT_MS:-45000}"
export LEGIBLE_VERIFY_TIMEOUT_MS

run_bounded() { # WALL_SECS CMD [ARGS...]
  perl "$HERE/run-bounded.pl" "$@"
}

run_init() { # ROOT WORKDIR [BUSDATE PREVDATE NEXTDATE]
  if [ -n "${3:-}" ]; then
    CB_ROOT="$1" CB_WORK="$2" BUSDATE="$3" PREVDATE="$4" NEXTDATE="$5" \
      run_bounded "$LEGIBLE_INIT_TIMEOUT" "$CB/scripts/init-data.sh" > /dev/null 2>&1
  else
    CB_ROOT="$1" CB_WORK="$2" \
      run_bounded "$LEGIBLE_INIT_TIMEOUT" "$CB/scripts/init-data.sh" > /dev/null 2>&1
  fi
}

run_steps() { # ROOT WORKDIR LOG: bounded run-eod in an already-initialized work directory
  CB_ROOT="$1" CB_WORK="$2" run_bounded "$LEGIBLE_EOD_TIMEOUT" "$CB/scripts/run-eod.sh" > "$3" 2>&1
}

# run_eod ROOTDIR LIBDIR WORKDIR LOG [SEED-DIR [INPUT-DIR]]: fresh init plus full EOD.
run_eod() {
  local r=$1 lib=$2 w=$3 log=$4 seeddir=${5:-} inputdir=${6:-}
  prepare_shadow "$r" "$lib" "$seeddir" "$inputdir"
  run_init "$r" "$w" && run_steps "$r" "$w" "$log"
}

# reload_daily_input ROOT WORKDIR INPUT-DIR LOG: rebuild today's TRANIN through the same LDTRAN
# loader init-data.sh uses, without resetting the masters. Used for an unseen second business day.
reload_daily_input() {
  local r=$1 w=$2 inputdir=$3 log=$4
  ls "$inputdir"/daytran-*.psv >/dev/null 2>&1 || return 0
  ( export CB_ROOT="$r" CB_WORK="$w"
    . "$CB/scripts/env.sh"
    cat "$inputdir"/daytran-*.psv > "$DD_TRANSEED"
    DD_TRANOUT="$DD_TRANIN" run_bounded "$LEGIBLE_INIT_TIMEOUT" "$CB/build/bin/LDTRAN" DAY > "$log" 2>&1 )
}

ensure_unseen_inputs() {
  [ -d "$OUT/unseen/input-day2" ] && [ -d "$OUT/unseen/input-ye" ] && [ -d "$OUT/unseen/seed-day2" ] && [ -d "$OUT/unseen/seed-ye" ] && return 0
  mkdir -p "$OUT/unseen"
  perl "$HERE/perturb-inputs.pl" "$CB" "$OUT/unseen" 99999
}

# run_eod_eval LIBDIR BASEDIR SNAPDIR: run the grading workload and snapshot it. In day1 mode this
# is the historical fresh 2026-09-30 EOD. In unseen mode Day 1 is only a baseline state transition;
# grading happens on an unseen second business day and an unseen year-end cycle, with snapshots
# prefixed day2. and ye. respectively. LIBDIR is swapped in only after the Day-1 baseline advance.
run_eod_eval() {
  local lib=$1 base=$2 snap=$3 rc=0 maxrc=0 d y
  if [ "$EOD_MODE" = day1 ]; then
    mkdir -p "$base"
    if run_eod "$base/root" "$lib" "$base/work" "$base/eod.log"; then rc=0; else rc=$?; fi
    "$HERE/snap.sh" "$base/work" "$snap"
    return "$rc"
  fi

  ensure_unseen_inputs
  rm -rf "${snap:?}"

  # Scenario A: advance a clean baseline through Seed Day 1, reload unseen transactions, then
  # grade the candidate/mutant on the second consecutive business day.
  d="$base/day2"; mkdir -p "$d"
  prepare_shadow "$d/root" "$CB/build/lib" "$OUT/unseen/seed-day2" ""
  if ! run_init "$d/root" "$d/work"; then maxrc=4; fi
  if run_steps "$d/root" "$d/work" "$d/day1-eod.log"; then rc=0; else rc=$?; fi
  [ "$rc" -gt "$maxrc" ] && maxrc=$rc
  swap_lib "$d/root" "$lib"
  swap_input "$d/root" "$OUT/unseen/input-day2"
  if ! reload_daily_input "$d/root" "$d/work" "$OUT/unseen/input-day2" "$d/ldtran-day2.log"; then
    [ "$maxrc" -lt 4 ] && maxrc=4
  fi
  if run_steps "$d/root" "$d/work" "$d/day2-eod.log"; then rc=0; else rc=$?; fi
  [ "$rc" -gt "$maxrc" ] && maxrc=$rc
  "$HERE/snap.sh" "$d/work" "$snap" day2.

  # Scenario B: a completely unseen year-end cycle, initialized directly at 2026-12-31.
  y="$base/ye"; mkdir -p "$y"
  prepare_shadow "$y/root" "$lib" "$OUT/unseen/seed-ye" "$OUT/unseen/input-ye"
  if ! run_init "$y/root" "$y/work" 20261231 20261230 20270102; then
    [ "$maxrc" -lt 4 ] && maxrc=4
  fi
  if run_steps "$y/root" "$y/work" "$y/ye-eod.log"; then rc=0; else rc=$?; fi
  [ "$rc" -gt "$maxrc" ] && maxrc=$rc
  "$HERE/snap.sh" "$y/work" "$snap" ye.
  return "$maxrc"
}

callee_source() { # CALLEE -> relative source under src/cobol, or empty
  local c=$1 d
  for d in common rules; do
    [ -f "$CB/src/cobol/$d/$c.cbl" ] && { printf '%s/%s.cbl\n' "$d" "$c"; return 0; }
  done
  return 1
}

auto_configure() {
  [ "$AUTO_CONF" = 1 ] || return 0
  local manifest="$OUT/translate/manifest.json" c rel f
  [ -f "$manifest" ] || return 0
  read -r LINKAGE RECORD_LEN < <(perl -MJSON::PP -0777e '
    my $m = decode_json(<>); my $p = $m->{linkage_params}[0] or exit 0;
    print "$p->{name} $p->{byte_length}\n";
  ' "$manifest" 2>/dev/null)
  if [ -z "$UT" ]; then
    for f in "$CB"/tests/unit/UT*.cbl; do
      [ -f "$f" ] || continue
      if grep -qiE "CALL[[:space:]]+['\"]${MODULE}['\"]" "$f"; then
        UT=$(basename "$f" .cbl)
        break
      fi
    done
  fi
  AUTO_CALLEES=()
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    case "$c" in ABENDRTN) continue ;; esac
    [[ "$c" =~ ^[A-Z0-9_-]+$ ]] || continue
    rel=$(callee_source "$c") || continue
    AUTO_CALLEES+=("$c")
  done < <(perl -MJSON::PP -0777e '
    my $m = decode_json(<>); my %seen;
    for my $key (qw(external_calls calls call_sites)) {
      my $v = $m->{$key} or next;
      my @items = ref($v) eq q(ARRAY) ? @$v : ();
      for my $x (@items) {
        my $t = ref($x) eq q(HASH) ? ($x->{target} // $x->{program} // $x->{name} // q()) : $x;
        $t = uc $t; print "$t\n" if length $t and !$seen{$t}++;
      }
    }
  ' "$manifest" 2>/dev/null)
  build_contract_args
  return 0
}

# CONTRACT_ARGS: legible verify-java options for the coupled and sequential cages, from the
# module's CONTRACTS (any of: recorded domain boundary search) and its translated callees.
build_contract_args() {
  CONTRACT_ARGS=()
  [ -n "$LINKAGE" ] && CONTRACT_ARGS+=(--linkage "$LINKAGE")
  local c dir
  for c in ${CONTRACTS:-}; do
    case $c in
      recorded)
        if [ "$AUTO_CONF" != 1 ] || [ -s "$OUT/recorded.txt" ]; then
          CONTRACT_ARGS+=(--recorded "$OUT/recorded.txt")
        fi ;;
      domain)
        if [ "$AUTO_CONF" != 1 ] || [ -s "$OUT/domain.txt" ]; then
          CONTRACT_ARGS+=(--domain "$OUT/domain.txt")
        fi ;;
      boundary | search) CONTRACT_ARGS+=("--$c") ;;
      *) echo "unknown contract $c in CONTRACTS" >&2; exit 2 ;;
    esac
  done
  if [ "$AUTO_CONF" = 1 ]; then
    if ((${#AUTO_CALLEES[@]})); then
      for c in "${AUTO_CALLEES[@]}"; do
        dir="$OUT/callees/$c"
        [ -f "$dir/Stage0Program.java" ] && CONTRACT_ARGS+=(--callee "$dir")
      done
    fi
  elif [ -n "$CALLEE" ] && [ "${CALLEE_MODE:-faithful}" = translated ]; then
    CONTRACT_ARGS+=(--callee "$OUT/callee")
  fi
  return 0
}
