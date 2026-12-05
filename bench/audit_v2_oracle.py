#!/usr/bin/env python3
"""Independent raw-source audit of the benchmark-v2 oracle.

Legible generated candidate facts for benchmark_v2.json, but the frozen oracle
should not rest on Legible alone. This script independently checks the exact
line-level facts against the raw fixed-format COBOL files and validates the
small dead-chain proofs used by the reachability tasks. It is intentionally a
narrow audit script, not a second COBOL compiler.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONFIG = ROOT / "bench" / "benchmark_v2.json"
CORPUS = ROOT / "corpora" / "orca"


def fail(message):
    raise AssertionError(message)


def decode_source(path):
    data = path.read_bytes()
    for encoding in ("utf-8", "cp932", "euc_jp"):
        try:
            return data.decode(encoding)
        except UnicodeDecodeError:
            pass
    return data.decode("utf-8", errors="replace")


def is_comment(line):
    return len(line) > 6 and line[6] in {"*", "/"}


def body(line):
    return line[7:72] if len(line) > 7 else ""


def upper_body(line):
    return body(line).upper()


def procedure_division_start(lines):
    for index, line in enumerate(lines, 1):
        if not is_comment(line) and re.search(r"(?<![A-Z0-9-])PROCEDURE\s+DIVISION", upper_body(line)):
            return index
    return 1


def in_area_a(text):
    # In fixed format, body() starts at column 8. Area-A headers begin
    # immediately there; Area-B statements are indented.
    return bool(text) and not text.startswith((" ", "\t"))


def require_active(lines, line_number, label):
    line = lines[line_number - 1]
    if is_comment(line):
        fail(f"{label}: line {line_number} is a comment: {line!r}")
    return line


def containing_section(lines, line_number):
    for index in range(line_number, 0, -1):
        line = lines[index - 1]
        if is_comment(line):
            continue
        text = upper_body(line)
        match = re.match(r"([A-Z0-9][A-Z0-9-]*)\s+SECTION\.", text) if in_area_a(text) else None
        if match:
            return match.group(1)
    return None


def scan_performs(lines):
    edges = []
    section = None
    procedure_start = procedure_division_start(lines)
    for line_number, line in enumerate(lines, 1):
        if line_number < procedure_start or is_comment(line):
            continue
        text = upper_body(line)
        section_match = re.match(r"([A-Z0-9][A-Z0-9-]*)\s+SECTION\.", text) if in_area_a(text) else None
        if section_match:
            section = section_match.group(1)
        for match in re.finditer(r"(?<![A-Z0-9-])PERFORM\s+(?!VARYING\b)([A-Z0-9][A-Z0-9-]*)", text):
            edges.append({"caller": section, "target": match.group(1), "line": line_number})
    return edges


def scan_calls(lines):
    calls = []
    section = None
    procedure_start = procedure_division_start(lines)
    for line_number, line in enumerate(lines, 1):
        if line_number < procedure_start or is_comment(line):
            continue
        text = upper_body(line)
        section_match = re.match(r"([A-Z0-9][A-Z0-9-]*)\s+SECTION\.", text) if in_area_a(text) else None
        if section_match:
            section = section_match.group(1)
        match = re.search(r"(?<![A-Z0-9-])CALL\s+([^\s.]+)", text)
        if match:
            token = match.group(1)
            calls.append({"procedure": section, "token": token, "line": line_number, "static": token.startswith(('"', "'"))})
    return calls


def scan_mcpfunc_writes(lines):
    writes = []
    for line_number, line in enumerate(lines, 1):
        if is_comment(line):
            continue
        text = upper_body(line)
        match = re.search(r"(?<![A-Z0-9-])MOVE\s+[\"']([^\"']*)[\"']\s+TO\s+([^.]*)", text)
        if not match:
            continue
        receivers = re.findall(r"[A-Z0-9][A-Z0-9-]*", match.group(2))
        if "MCP-FUNC" in receivers:
            writes.append({"line": line_number, "value": match.group(1)})
    return writes


def scan_procedure_declarations(lines):
    section = None
    declarations = []
    procedure_start = procedure_division_start(lines)
    for line_number, line in enumerate(lines, 1):
        if line_number < procedure_start or is_comment(line):
            continue
        text = upper_body(line)
        section_match = re.match(r"([A-Z0-9][A-Z0-9-]*)\s+SECTION\.", text) if in_area_a(text) else None
        if section_match:
            section = section_match.group(1)
            declarations.append({"name": section, "kind": "section", "section": None, "line": line_number})
            continue
        paragraph_match = re.match(r"([A-Z0-9][A-Z0-9-]*)\s*\.\s*$", text) if in_area_a(text) else None
        if paragraph_match:
            declarations.append({"name": paragraph_match.group(1), "kind": "paragraph", "section": section, "line": line_number})
    return declarations


def canonical(rows):
    return sorted(json.dumps(row, sort_keys=True, ensure_ascii=False) for row in rows)


def require_equal(actual, expected, label):
    if canonical(actual) != canonical(expected):
        fail(f"{label}\nactual={json.dumps(actual, indent=2, ensure_ascii=False)}\nexpected={json.dumps(expected, indent=2, ensure_ascii=False)}")


def textual_references(lines, name):
    references = []
    for line_number, line in enumerate(lines, 1):
        if name not in upper_body(line):
            continue
        if re.match(r"\s*" + re.escape(name) + r"\s+SECTION\.", upper_body(line)):
            continue
        references.append({
            "line": line_number,
            "status": "commented_out" if is_comment(line) else "active",
            "section": containing_section(lines, line_number),
            "text": line.strip(),
        })
    return references


def check_no_extra_references(lines, name, allowed_lines, label):
    refs = textual_references(lines, name)
    actual = sorted(ref["line"] for ref in refs)
    if actual != sorted(allowed_lines):
        fail(f"{label}: references to {name} are {actual}, expected exactly {sorted(allowed_lines)}: {refs}")
    return refs


def load_sources(config):
    sources = {}
    for program, spec in config["programs"].items():
        path = CORPUS / spec["source"]
        if not path.is_file():
            fail(f"missing source {path}")
        sources[program] = decode_source(path).splitlines()
    return sources


def audit_entry_and_range_controls(lines_by_program):
    for program, lines in lines_by_program.items():
        procedure_start = procedure_division_start(lines)
        first_section = None
        exit_program_line = None
        for line_number in range(procedure_start, len(lines) + 1):
            line = lines[line_number - 1]
            if is_comment(line):
                continue
            text = upper_body(line)
            section_match = re.match(r"([A-Z0-9][A-Z0-9-]*)\s+SECTION\.", text) if in_area_a(text) else None
            if section_match:
                if first_section is None:
                    first_section = line_number
                elif exit_program_line is None:
                    fail(f"{program}: initial entry section reaches a second section before EXIT PROGRAM")
                    break
            if first_section is not None and re.search(r"(?<![A-Z0-9-])EXIT\s+PROGRAM", text):
                exit_program_line = line_number
        if first_section is None or exit_program_line is None:
            fail(f"{program}: could not independently confirm initial EXIT PROGRAM control boundary")
        for line_number, line in enumerate(lines, 1):
            if is_comment(line):
                continue
            text = upper_body(line)
            if re.search(r"(?<![A-Z0-9-])PERFORM\b.*\bTHRU\b", text):
                fail(f"{program}: unaudited PERFORM THRU at line {line_number}")
            if re.search(r"(?<![A-Z0-9-])ALTER\b", text):
                fail(f"{program}: unaudited ALTER at line {line_number}")
            if len(line) > 6 and line[6] == "-":
                fail(f"{program}: unaudited fixed-format continuation at line {line_number}")


def audit_reachability_proofs(lines_by_program):
    # These checks prove the crucial closure property behind the dead-chain
    # tasks: every textual reference chain bottoms out in either a comment or
    # an unreferenced section. They intentionally use raw text rather than
    # Legible's graph.
    kt02 = lines_by_program["ORCGKT02"]
    refs = check_no_extra_references(kt02, "970-JYURRK-READ-SEC", [5294, 5356], "kt02 target closure")
    if any(ref["status"] != "active" or ref["section"] != "45051-YAKFTN-MAESET-SEC" for ref in refs):
        fail(f"kt02 target references are not both active inside the dead caller: {refs}")
    caller_refs = check_no_extra_references(kt02, "45051-YAKFTN-MAESET-SEC", [4355], "kt02 caller closure")
    if caller_refs[0]["status"] != "commented_out":
        fail(f"kt02 dead caller has an active incoming reference: {caller_refs}")

    s02 = lines_by_program["ORCGS02"]
    refs = check_no_extra_references(s02, "911-DBSELECT-SEC", [9427], "s02 target closure")
    if refs[0]["status"] != "active" or refs[0]["section"] != "910-DBABORT-SEC":
        fail(f"s02 target reference mismatch: {refs}")
    check_no_extra_references(s02, "910-DBABORT-SEC", [], "s02 caller closure")

    kt01 = lines_by_program["ORCGKT01"]
    target_refs = check_no_extra_references(kt01, "910-TENSU-READ-SEC", [2834, 2864, 2878], "kt01 target closure")
    expected_sections = {2834: "32011-SRYACT-HEN1-SEC", 2864: "32012-SRYACT-HEN2-SEC", 2878: "32012-SRYACT-HEN2-SEC"}
    for ref in target_refs:
        if ref["status"] != "active" or ref["section"] != expected_sections[ref["line"]]:
            fail(f"kt01 target reference mismatch: {ref}")
    check_no_extra_references(kt01, "32011-SRYACT-HEN1-SEC", [2799], "kt01 level-1 closure")
    refs = check_no_extra_references(kt01, "3201-SRYACT-HEN-SEC", [2738, 2748], "kt01 level-2 closure")
    by_line = {ref["line"]: ref for ref in refs}
    if by_line[2738]["status"] != "commented_out" or by_line[2748]["status"] != "active" or by_line[2748]["section"] != "3201-TOUCHKSET-SEC":
        fail(f"kt01 level-2 reference mismatch: {refs}")
    refs = check_no_extra_references(kt01, "3201-TOUCHKSET-SEC", [2673], "kt01 level-3 closure")
    if refs[0]["status"] != "active" or refs[0]["section"] != "320-SPA-CHKSET-SEC":
        fail(f"kt01 level-3 reference mismatch: {refs}")
    check_no_extra_references(kt01, "320-SPA-CHKSET-SEC", [], "kt01 root closure")


def audit_tasks(config, lines_by_program):
    edges = {program: scan_performs(lines) for program, lines in lines_by_program.items()}
    calls = {program: scan_calls(lines) for program, lines in lines_by_program.items()}
    writes = {program: scan_mcpfunc_writes(lines) for program, lines in lines_by_program.items()}
    declarations = {program: scan_procedure_declarations(lines) for program, lines in lines_by_program.items()}

    for task in config["tasks"]:
        program = task["program"]
        lines = lines_by_program[program]
        task_id = task["id"]

        if task_id.endswith("dead_chain_reachability"):
            check = {c["path"]: c for c in task["checks"]}
            line_number = check["reference_line"]["value"]
            target = re.search(r"Is ([A-Z0-9-]+) reachable", task["question"]).group(1)
            line = require_active(lines, line_number, task_id)
            if not re.search(r"(?<![A-Z0-9-])PERFORM\s+" + re.escape(target) + r"\b", upper_body(line)):
                fail(f"{task_id}: line {line_number} is not an active PERFORM of {target}: {line!r}")
            section = containing_section(lines, line_number)
            if section != check["referencing_procedure"]["value"]:
                fail(f"{task_id}: containing section {section} != {check['referencing_procedure']['value']}")

        elif task_id in {"kt02_rrk_callers", "s02_dbselect910_callers"}:
            expected = task["checks"][0]["expected"]
            target = "4100-RRKKOUSIN-SEC" if task_id.startswith("kt02") else "910-DBSELECT-SEC"
            actual = [{"caller": edge["caller"], "line": edge["line"]} for edge in edges[program] if edge["target"] == target]
            require_equal(actual, expected, task_id)
            for row in expected:
                require_active(lines, row["line"], task_id)

        elif task_id == "kt01_entry_performs":
            expected = task["checks"][0]["expected"]
            actual = [{"target": edge["target"], "line": edge["line"]} for edge in edges[program] if edge["caller"] == "000-PROC-SEC"]
            require_equal(actual, expected, task_id)

        elif task_id.endswith("mcpfunc_literal_writes"):
            require_equal(writes[program], task["checks"][0]["expected"], task_id)
            for row in task["checks"][0]["expected"]:
                require_active(lines, row["line"], task_id)

        elif task_id.endswith("static_call_census"):
            scanned = calls[program]
            static = [call for call in scanned if call["static"]]
            dynamic = [call for call in scanned if not call["static"]]
            distinct = {call["token"].strip("\"'") for call in static}
            checks = {c["path"]: c["value"] for c in task["checks"]}
            actual = {"static_statements": len(static), "distinct_static_targets": len(distinct), "dynamic_statements": len(dynamic)}
            if actual != checks:
                fail(f"{task_id}: independent census {actual} != oracle {checks}")

        elif task_id == "s02_dynamic_calls":
            actual = []
            for call in calls[program]:
                if not call["static"]:
                    actual.append({"procedure": call["procedure"], "target": call["token"], "line": call["line"]})
            require_equal(actual, task["checks"][0]["expected"], task_id)

        elif task_id.endswith("duplicate_paragraphs"):
            expected = task["checks"][0]["expected"]
            counts = {}
            for declaration in declarations[program]:
                if declaration["kind"] == "paragraph":
                    counts[declaration["name"]] = counts.get(declaration["name"], 0) + 1
            actual = [
                {"name": row["name"], "section": row["section"], "line": row["line"]}
                for row in declarations[program]
                if row["kind"] == "paragraph" and counts[row["name"]] > 1
            ]
            require_equal(actual, expected, task_id)
            for row in expected:
                line = require_active(lines, row["line"], task_id)
                if not upper_body(line).startswith(row["name"] + "."):
                    fail(f"{task_id}: declaration line mismatch for {row}: {line!r}")

        elif task_id.endswith("mcparea_status"):
            line_number = {c["path"]: c for c in task["checks"]}["line"]["value"]
            line = require_active(lines, line_number, task_id)
            if "COPY" not in upper_body(line) or "MCPAREA" not in upper_body(line):
                fail(f"{task_id}: line {line_number} is not COPY MCPAREA: {line!r}")

        elif task_id == "kt01_visual_confusable_name":
            line = require_active(lines, 9420, task_id)
            if not upper_body(line).startswith("51O-GSRAUTH-EXT."):
                fail(f"{task_id}: unexpected declaration line: {line!r}")
            matches = [row for row in declarations[program] if "O" in row["name"].split("-")[0] and any(ch.isdigit() for ch in row["name"].split("-")[0])]
            if len(matches) != 1 or matches[0]["name"] != "51O-GSRAUTH-EXT" or matches[0]["line"] != 9420:
                fail(f"{task_id}: independent confusable scan mismatch: {matches}")

        else:
            fail(f"audit script does not recognize task {task_id}")


def main():
    config = json.loads(CONFIG.read_text(encoding="utf-8"))
    lines_by_program = load_sources(config)
    audit_entry_and_range_controls(lines_by_program)
    audit_reachability_proofs(lines_by_program)
    audit_tasks(config, lines_by_program)
    print("benchmark-v2 oracle audit passed")


if __name__ == "__main__":
    try:
        main()
    except AssertionError as exc:
        print(f"oracle audit failed: {exc}", file=sys.stderr)
        sys.exit(1)
