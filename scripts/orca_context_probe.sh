#!/bin/sh
# Deterministic ORCGM01 smoke probe plus context-size measurement.
# Byte counts are a proxy for context cost, not a direct tokenizer measurement.
set -eu

ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$ROOT"
BIN=${LEGIBLE_BIN:-target/release/legible}
FILE=${ORCA_FILE:-corpora/orca/cobol/orca00/ORCGM01.CBL}
COPY_PATH=${ORCA_COPY_PATH:-corpora/orca/cobol/copy}

if [ ! -x "$BIN" ]; then
    echo "missing release binary: $BIN" >&2
    echo "run: cargo build --release" >&2
    exit 2
fi
if [ ! -f "$FILE" ] || [ ! -d "$COPY_PATH" ]; then
    echo "ORCA corpus not present; corpora/ is intentionally gitignored" >&2
    exit 2
fi

TMP=$(mktemp -d /tmp/legible-orca-probe.XXXXXX)
trap 'rm -rf "$TMP"' EXIT

run_select() {
    name=$1
    select=$2
    if [ "$select" = full ]; then
        "$BIN" "$FILE" --copy-path "$COPY_PATH" --out "$TMP/$name.out"
    else
        "$BIN" "$FILE" --copy-path "$COPY_PATH" --select "$select" --out "$TMP/$name.out"
    fi
}

size_line() {
    label=$1
    path=$2
    bytes=$(wc -c < "$path" | tr -d ' ')
    lines=$(wc -l < "$path" | tr -d ' ')
    printf '%-28s %8s bytes %6s lines\n' "$label" "$bytes" "$lines"
}

expect() {
    name=$1
    pattern=$2
    description=$3
    if grep -Fq "$pattern" "$TMP/$name.out"; then
        printf 'probe %-24s ok   %s\n' "$name" "$description"
    else
        printf 'probe %-24s FAIL %s\n' "$name" "$description" >&2
        echo "missing pattern: $pattern" >&2
        exit 1
    fi
}

run_select full full
run_select summary summary
run_select procedures procedures
run_select proc_dbselect proc:910-DBSELECT-SEC
run_select callers_dbselect callers:910-DBSELECT-SEC
run_select flow_mcp_func flow:MCP-FUNC
run_select diagnostics diagnostics

size_line raw-source "$FILE"
for name in full summary procedures proc_dbselect callers_dbselect flow_mcp_func diagnostics; do
    size_line "$name" "$TMP/$name.out"
done

expect summary 'stats procedures=69 reachable=67 unreachable=2' 'ORCGM01 procedure/reachability counts'
expect summary 'copy-summary total=38 resolved=36 resolved-template=1 unresolved=1' 'copybook resolution counts'
expect proc_dbselect 'edge file=1 kind=perform from=3102-BGCOLORS-INIT-SEC to=910-DBSELECT-SEC' 'DBSELECT perform edge'
expect proc_dbselect 'call file=1 from=910-DBSELECT-SEC target=ORCDBMAIN' 'DBSELECT external call'
expect callers_dbselect 'edge file=1 kind=perform from=3102-BGCOLORS-INIT-SEC to=910-DBSELECT-SEC' 'DBSELECT caller edge'
expect flow_mcp_func 'query-stats matches=6' 'MCP-FUNC flow count'
expect diagnostics 'kind=unresolved-copy' 'unresolved copy diagnostic'
expect diagnostics 'target=MCPAREA' 'MCPAREA is explicit unknown'
