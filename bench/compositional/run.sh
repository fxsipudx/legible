#!/bin/bash
# run.sh -> setup, then judge the control and every mutant of MODULE (default CTRRULE);
# prints results TSV to stdout.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
export MODULE="${MODULE:-CTRRULE}"; export CONF="${CONF:-$MODULE}"; export OUT="${OUT:-/tmp/legible-compositional/$CONF}"
"$HERE/setup.sh" >&2
printf "id\tcompile\tut_failed\tcage_isolated\tcage_coupled\teod_rc\teod_changed\tcage_sequential\n"
for f in "$OUT"/muts/[0-9][0-9][0-9].cbl; do "$HERE/judge.sh" "$(basename "$f" .cbl)" 2>/dev/null; done
