#!/usr/bin/env python3
"""Independent raw-source audit of bench/xprog_questions.json. Does not use Legible."""
import collections
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "corpora" / "orca" / "cobol"
SEC = re.compile(r"^ {0,3}([A-Z0-9][A-Z0-9-]*)\s+SECTION\s*\.", re.I)


def read_lines(path):
    out = []
    for number, line in enumerate(path.read_bytes().decode("latin-1").split("\n"), 1):
        line = line.rstrip("\r")
        indicator = line[6] if len(line) > 6 else " "
        out.append((number, indicator in "*/Dd", line[7:72] if len(line) > 7 else ""))
    return out


def sections(lines):
    found, started = [], False
    for number, comment, body in lines:
        if comment:
            continue
        if re.search(r"PROCEDURE\s+DIVISION", body, re.I):
            started = True
        elif started and SEC.match(body):
            found.append((number, SEC.match(body).group(1).upper()))
    return found


def section_of(secs, line):
    current = None
    for number, name in secs:
        if number > line:
            break
        current = name
    return current


def live_sections(lines, secs):
    names = {name for _, name in secs}
    edges = collections.defaultdict(set)
    for number, comment, body in lines:
        if comment:
            continue
        for match in re.finditer(r"\b(?:PERFORM|GO\s+TO|THRU|THROUGH)\s+([A-Z0-9][A-Z0-9-]*)", body, re.I):
            if match.group(1).upper() in names:
                edges[section_of(secs, number)].add(match.group(1).upper())
    seen, stack = {secs[0][1]}, [secs[0][1]]
    while stack:
        for target in edges[stack.pop()]:
            if target not in seen:
                seen.add(target)
                stack.append(target)
    return seen


def canon(values):
    return sorted(json.dumps(value, sort_keys=True) for value in values)


def main():
    config = json.loads((ROOT / "bench" / "xprog_questions.json").read_text(encoding="utf-8"))
    expected = {check_id: check["expected"] for task in config["tasks"] for check_id, check in ((task["id"] + "." + c["path"], c) for c in task["checks"])}
    programs, copybooks = {}, {}
    for directory, _, names in os.walk(CORPUS):
        for name in names:
            path = Path(directory) / name
            if name.upper().endswith(".CBL"):
                programs[name[:-4].upper()] = read_lines(path)
            else:
                copybooks[name] = read_lines(path)
    assert len(programs) == 1730, len(programs)
    actual = {}

    def active_calls(lines, target):
        return [n for n, c, b in lines if not c and re.search(r'\bCALL\s+"%s"' % re.escape(target), b)]

    live, dead = [], []
    for name, lines in programs.items():
        hits = active_calls(lines, "ORCSQRCSV")
        if hits:
            secs = sections(lines)
            reachable = live_sections(lines, secs)
            (live if any(section_of(secs, h) in reachable for h in hits) else dead).append(name)
    actual["xp_live_callers.live"], actual["xp_live_callers.dead_only"] = live, dead

    def includers(copybook, pool):
        pattern = re.compile(r'\bCOPY\s+"?%s"?[\s.]' % re.escape(copybook), re.I)
        return sorted(name for name, lines in pool.items() if any(not c and pattern.search(b + " ") for _, c, b in lines))

    actual["xp_copybook_impact.direct"] = includers("CPSK3101.INC", programs)
    parents = includers("CPSK3101.INC", copybooks)
    assert all(not includers(parent, copybooks) for parent in parents), "deeper nesting needs manual review"
    actual["xp_copybook_impact.indirect"] = [{"program": p, "via": parent} for parent in parents for p in includers(parent, programs)]

    calls, moves = [], []
    for name, lines in programs.items():
        own = [{"program": name, "line": n} for n, c, b in lines if not c and re.search(r"\bCALL\s+WRK-SEIKYU-PG\b", b)]
        if own:
            calls += own
            moves += [{"program": name, "line": n, "value": m.group(1)} for n, c, b in lines if not c for m in [re.search(r'\bMOVE\s+"([^"]*)"\s+TO\s+WRK-SEIKYU-PG\b', b)] if m]
            for n, c, b in lines:
                if not c and re.match(r"\s*TO\s+WRK-SEIKYU-PG\b", b):
                    previous = next(pb for pn, pc, pb in reversed(lines[: n - 1]) if not pc and pb.strip())
                    assert '"' not in previous, f"split literal MOVE needs manual review: {name}:{n}"
    actual["xp_dynamic_targets.calls"], actual["xp_dynamic_targets.literal_moves"] = calls, moves

    family = sorted(name for name in programs if name.startswith("ORCGQAPI"))
    actual["xp_uncalled.family"] = family
    actual["xp_uncalled.uncalled"] = [f for f in family if not any(active_calls(lines, f) for lines in programs.values())]

    def callees(name):
        return sorted({m.group(1) for _, c, b in programs[name] if not c for m in re.finditer(r'\bCALL\s+"([A-Za-z0-9-]+)"', b)})

    depth, queue, missing = {"ORCSTEIKI01": 0}, ["ORCSTEIKI01"], set()
    while queue:
        current = queue.pop(0)
        for callee in callees(current):
            if callee.upper() not in programs:
                missing.add(callee)
            elif callee.upper() not in depth:
                depth[callee] = depth[current] + 1
                queue.append(callee)
    actual["xp_call_closure.reachable"] = [{"program": p, "depth": d} for p, d in depth.items() if d]
    actual["xp_call_closure.not_in_corpus"] = sorted(missing)

    failed = False
    for key in sorted(expected):
        if canon(expected[key]) != canon(actual[key]):
            failed = True
            print(f"MISMATCH {key}\n  oracle: {canon(expected[key])}\n  raw:    {canon(actual[key])}")
    if failed or set(expected) != set(actual):
        sys.exit(1)
    print(f"xprog oracle audit passed ({len(expected)} checks)")


if __name__ == "__main__":
    main()
