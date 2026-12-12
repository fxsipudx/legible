#!/bin/bash
# hybrid.sh CANDIDATE.java [LABEL] -> runs the grading EOD workload with MODULE replaced by a
# Java program and prints one TSV line:  label  eod_rc  shim_errors  eod_changed_sections
# CANDIDATE.java defines `public class CandidateProgram implements ProgramContract` (it may use
# Legible's CobolRuntime; use `stage0` as CANDIDATE to run Legible's own Stage-0 translation).
# The module's COBOL callers are unchanged: they CALL a C shim (shim.c) that runs the Java in a
# JVM inside the batch step; the Java's CALLs go back to the real COBOL callees.
# Needs a prepared $OUT (setup.sh: translate/, snap-base/). EOD_MODE=unseen uses the same day2/ye
# held-out workload as judge.sh; CONF=AUTO needs no module configuration file.
set -euo pipefail
. "$(cd "$(dirname "$0")/.." && pwd)/common.sh"
cand=$1; label=${2:-$(basename "$cand" .java)}
H="$OUT/hybrid/$label"
if ! err=$("$HERE/hybrid/build-shim.sh" "$cand" "$H"); then
  printf "%s\t%s\t-\t-\n" "$label" "${err:-shim-build-failed}"; exit 0
fi
rc=0; run_eod_eval "$H/lib" "$H" "$H/snap" || rc=$?
shim=$(cat "$H"/*.log "$H"/day2/*.log "$H"/ye/*.log "$H"/work/output/eod-*.log "$H"/day2/work/output/eod-*.log "$H"/ye/work/output/eod-*.log 2>/dev/null | grep -c 'legible-shim\|Exception' || true)
changed=$(diff -rq "$OUT/snap-base" "$H/snap" 2>&1 | sed -E 's#^Files .*/snap-base/([^ ]+) and .*#\1#; s#^Only in [^:]*: ##' | sort -u | paste -sd, - || true)
printf "%s\t%s\t%s\t%s\n" "$label" "$rc" "$shim" "${changed:-none}"
