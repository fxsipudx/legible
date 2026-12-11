#!/bin/bash
# snap.sh WORKDIR SNAPDIR [PREFIX] -> logical snapshot of an EOD run, one file per section.
# Compare two snapshots with: diff -rq SNAPDIR1 SNAPDIR2  (byte-exact, no text parsing).
# BDB masters: sorted key/record pairs (physical .idx bytes differ run to run).
# Other outputs: verbatim bytes, except wall-clock times masked (alerts.dat timestamps,
# ACH file-header creation time). Step logs are excluded. PREFIX namespaces several scenarios
# in one snapshot directory (for example day2. and ye.).
W=$1; S=$2; P=${3:-}
if [ -z "$P" ]; then
  rm -rf "${S:?}"
else
  rm -f "$S/$P"* 2>/dev/null || true
fi
mkdir -p "$S"
DB_DUMP=${DB_DUMP:-$(ls /opt/homebrew/opt/berkeley-db/bin/db_dump 2>/dev/null || command -v db_dump)}
for f in "$W"/master/*.idx; do
  "$DB_DUMP" -p "$f" 2>/dev/null | sed -n '/HEADER=END/,/DATA=END/p' | grep -v 'HEADER=END\|DATA=END' | paste - - | LC_ALL=C sort > "$S/${P}master.$(basename "$f")"
done
for f in "$W"/master/*.dat "$W"/master/*.psv "$W"/output/*; do
  case "$f" in *.log) continue ;; esac
  LC_ALL=C perl -pe 's/(\d{8})(\d{6,8})/$1XXXXXX/g if $ARGV =~ m{/alerts\.dat$}; s/^(101.{20}\d{6})\d{4}/$1XXXX/' "$f" > "$S/${P}$(basename "$(dirname "$f")").$(basename "$f")"
done
