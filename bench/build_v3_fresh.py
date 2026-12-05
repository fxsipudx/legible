#!/usr/bin/env python3
"""Generate bench/benchmark_v3_fresh.json for programs never used in earlier screens.

Candidate facts come from Legible JSONL artifacts; every expected value is then
checked against the independent raw-source scanners in audit_v2_oracle.py, and
generation fails on any disagreement.
"""
import collections
import importlib.util
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("audit_v2", Path(__file__).with_name("audit_v2_oracle.py"))
audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(audit)

PROGRAMS = {"ORCGJ04": "cobol/orca24/ORCGJ04.CBL", "ORCGU02": "cobol/orca11/ORCGU02.CBL", "ORCGI06": "cobol/orca31/ORCGI06.CBL"}
REACH = "entry|performed|entry+performed|none"


def artifact(source):
    result = subprocess.run(
        [str(ROOT / "target" / "release" / "legible"), source, "--copy-path", "cobol/copy", "--format", "jsonl"],
        cwd=ROOT / "corpora" / "orca", capture_output=True, text=True, check=True,
    )
    return [json.loads(line) for line in result.stdout.splitlines()]


def raw_live_sections(lines, performs):
    declared = [d["name"] for d in audit.scan_procedure_declarations(lines) if d["kind"] == "section"]
    edges = collections.defaultdict(set)
    for edge in performs:
        edges[edge["caller"]].add(edge["target"])
    seen, stack = {declared[0]}, [declared[0]]
    while stack:
        for target in edges[stack.pop()]:
            if target in declared and target not in seen:
                seen.add(target)
                stack.append(target)
    return seen


def build(program, source):
    records = artifact(source)
    lines = audit.decode_source(ROOT / "corpora" / "orca" / source).splitlines()
    key = program.lower()
    performs = audit.scan_performs(lines)
    procs = {r["name"]: r for r in records if r["type"] == "proc" and r["file"] == 1 and r["kind"] == "section"}
    tasks = []

    by_target = collections.defaultdict(list)
    for edge in performs:
        by_target[edge["target"]].append({"caller": edge["caller"], "line": edge["line"]})
    target = sorted((t for t, e in by_target.items() if 4 <= len(e) <= 7 and t in procs and len({x["caller"] for x in e}) >= 3), key=lambda t: (-len(by_target[t]), t))[0]
    legible_edges = sorted((r["line"] for r in records if r["type"] == "edge" and r["kind"] == "perform" and r["to"] == target))
    assert legible_edges == sorted(e["line"] for e in by_target[target]), (program, target)
    tasks.append({"id": f"{key}_callers", "program": program, "points": 5,
                  "question": f"List every active direct PERFORM statement whose target is {target} in {program}.CBL. Include each statement separately, do not include commented-out references, and do not infer transitive callers.",
                  "fields": {"edges": "array of objects with exactly the keys caller (exact name of the section containing the PERFORM) and line (integer source line)"},
                  "checks": [{"path": "edges", "op": "weighted_set", "points": 5, "expected": by_target[target]}]})

    writes = audit.scan_mcpfunc_writes(lines)
    legible_writes = sorted((r["line"], r["reads"][0][8:]) for r in records if r["type"] == "flow" and r["file"] == 1 and r["op"] == "MOVE" and "MCP-FUNC" in r["writes"] and r["reads"] and r["reads"][0].startswith("literal:"))
    assert legible_writes == sorted((w["line"], w["value"]) for w in writes) and writes, program
    tasks.append({"id": f"{key}_mcpfunc_writes", "program": program, "points": 5,
                  "question": f"List every active simple MOVE statement in {program}.CBL that writes a string literal to MCP-FUNC, including writes inside unreachable sections.",
                  "fields": {"writes": "array of objects with exactly the keys line (integer source line) and value (the literal without quotes)"},
                  "checks": [{"path": "writes", "op": "weighted_set", "points": 5, "expected": writes}]})

    calls = audit.scan_calls(lines)
    static = [c for c in calls if c["static"]]
    census = {"static_statements": len(static), "distinct_static_targets": len({c["token"].strip("\"'").upper() for c in static}), "dynamic_statements": len(calls) - len(static)}
    legible_calls = [r for r in records if r["type"] == "call" and r["file"] == 1]
    assert census["static_statements"] == sum(not c["target"].startswith("variable:") for c in legible_calls), program
    assert census["dynamic_statements"] == sum(c["target"].startswith("variable:") for c in legible_calls), program
    tasks.append({"id": f"{key}_call_census", "program": program, "points": 3,
                  "question": f"In the main {program}.CBL source (not copybooks), count active CALL statements. Report static_statements as all literal-target CALL statements, distinct_static_targets as the number of distinct literal targets, and dynamic_statements as CALL statements whose target is a data name.",
                  "fields": {name: "integer" for name in census},
                  "checks": [{"path": name, "op": "eq", "points": 1, "value": value} for name, value in census.items()]})

    live = raw_live_sections(lines, performs)
    dead = sorted(name for name, proc in procs.items() if proc["reach"] == "none" and name not in live and by_target.get(name))
    assert dead, f"{program}: no dead section with an active PERFORM"
    assert all((name in live) == (proc["reach"] != "none") for name, proc in procs.items()), f"{program}: reachability disagreement"
    victim = dead[0]
    refs = by_target[victim]
    assert all(r["caller"] not in live for r in refs)
    tasks.append({"id": f"{key}_dead_section", "program": program, "points": 5,
                  "question": f"Is {victim} reachable by a conservative static path from the program entry of {program}.CBL? List every active PERFORM of it, and say whether each containing section is itself reachable. An active PERFORM inside unreachable code does not make its target reachable.",
                  "fields": {"reach": REACH, "performs": f"array of objects with exactly the keys caller (exact name of the containing section), line (integer source line) and caller_reach ({REACH})"},
                  "checks": [{"path": "reach", "op": "eq", "points": 2, "value": "none"},
                             {"path": "performs", "op": "weighted_set", "points": 3, "expected": [{"caller": r["caller"], "line": r["line"], "caller_reach": "none"} for r in refs]}]})

    copies = [r for r in records if r["type"] == "copy" and r["name"].upper() == "MCPAREA"]
    assert len(copies) == 1 and copies[0]["status"] == "unresolved" and "MCPAREA" in audit.upper_body(lines[copies[0]["line"] - 1])
    tasks.append({"id": f"{key}_mcparea", "program": program, "points": 2,
                  "question": f"Using only the files supplied in the run directory, what is the resolution status and source line of COPY MCPAREA in {program}.CBL? Do not infer generated contents.",
                  "fields": {"status": "resolved|resolved-template|unresolved|cycle", "line": "integer source line"},
                  "checks": [{"path": "status", "op": "eq", "points": 1, "value": "unresolved"}, {"path": "line", "op": "eq", "points": 1, "value": copies[0]["line"]}]})
    return tasks


def main():
    base = json.loads((ROOT / "bench" / "benchmark_v2.json").read_text(encoding="utf-8"))
    config = {
        "version": "legible-bench/3-fresh",
        "name": "ORCA fresh-program selector-ergonomics check (exploratory)",
        "status": "exploratory, not preregistered; compares the old and new select interface on programs never used in earlier screens",
        "model_settings": base["model_settings"],
        "devin_model_settings": base["devin_model_settings"],
        "design": {"conditions": ["select"], "replicates": 2, "programs": list(PROGRAMS)},
        "programs": {name: {"source": source, "copy_path": "cobol/copy", "description": "large fixed-format ORCA program not used in v1/v2"} for name, source in PROGRAMS.items()},
        "tasks": [task for name, source in PROGRAMS.items() for task in build(name, source)],
    }
    out = ROOT / "bench" / "benchmark_v3_fresh.json"
    out.write_text(json.dumps(config, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"wrote {out} with {len(config['tasks'])} audited tasks, {sum(t['points'] for t in config['tasks'])} points")


if __name__ == "__main__":
    sys.exit(main())
