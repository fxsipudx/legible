#!/usr/bin/env python3
"""Build a compact corpus-level index from Legible batch JSONL artifacts."""
import argparse
import json
from pathlib import Path
import sys

RECORD_FILES = {
    "call": "calls.jsonl",
    "copy": "copies.jsonl",
    "proc": "procedures.jsonl",
    "edge": "edges.jsonl",
    "flow": "flows.jsonl",
    "diagnostic": "diagnostics.jsonl",
}

GUIDE = """# Legible corpus index guide

This index is a conservative static extraction of COBOL structure, not compiler
semantics. It is grep-friendly JSONL: one self-contained JSON object per line.
`program` is always the first field. Source file integer ids from the raw
artifacts have been replaced by their path strings; absent copy targets are null.

## Files

- `programs.jsonl`: one row per program. Fields: `program`, `path` (artifact-relative
  source path), `lines`, `bytes`, `procedures`, `unreachable_procedures`,
  `static_calls`, `dynamic_calls`, `copy_events`, `unresolved_copies`.
- `calls.jsonl`: static and dynamic external CALL statements. Important fields:
  `program`, `file`, `from` (containing procedure), `target`, `line`, `dynamic`,
  `from_reach`. Dynamic targets are written as `variable:<data-name>`; other
  targets are statically quoted literal names. `from_reach` is the containing
  procedure's reach value when that procedure name is unambiguous, otherwise null.
- `copies.jsonl`: COPY events. Important fields: `program`, `file`, `line`, `name`,
  `status`, `path_file`, `depth`. `status` is `resolved`, `resolved-template`
  (a `.in` template), `unresolved`, or `cycle`; `path_file` is the resolved path
  or null. `depth` is 0 for a COPY in
  program source and positive for nested copybook expansion.
- `procedures.jsonl`: sections and paragraphs. Fields include `name`, `kind`,
  `line`, `section`, `reach`, `terminal`, and `unconditional_goto`.
- `edges.jsonl`: intra-program control-flow edges. `kind` is `fallthrough`,
  `perform`, or `goto`; `qualifier` may qualify the target; `resolution` records
  static resolution status.
- `flows.jsonl`: simple dataflow facts. `from` is the containing procedure;
  `op` is the operation. `reads` and `writes` are arrays of data names, with
  operands marked `literal:<value>`, `constant:<name>`, or `file:<name>` where applicable.
- `diagnostics.jsonl`: extraction warnings/info such as unresolved copies,
  unresolved procedure references, and duplicate procedure names.

## Reach values

- `entry`: reachable by entry fallthrough/control flow.
- `performed`: reachable as the target of a PERFORM.
- `entry+performed`: both kinds of reachability apply.
- `none`: no conservative static path from the program entry was found.

These labels are deliberately approximate: ALTER, dynamic dispatch, ambiguity,
and unusual control flow can make real runtime behavior differ.

## Example queries

```sh
jq -r 'select(.dynamic) | [.program,.line,.target] | @tsv' calls.jsonl
jq -r 'select(.from_reach=="none") | [.program,.from,.line,.target] | @tsv' calls.jsonl
jq -r 'select(.status=="unresolved") | [.program,.file,.line,.name] | @tsv' copies.jsonl
jq -r 'select(.depth>0) | [.program,.name,.path_file,.depth] | @tsv' copies.jsonl
jq -r 'select(.reach=="none") | [.program,.name,.line] | @tsv' procedures.jsonl
rg '"op":"MOVE"' flows.jsonl | head
```
"""


def artifact_relative_path(root, path):
    relative = path.relative_to(root).as_posix()
    if relative.endswith(".jsonl"):
        relative = relative[:-6]
    return relative


def load_artifact(path, root):
    records = []
    files = {}
    meta = None
    with open(path, encoding="utf-8") as handle:
        for line_number, line in enumerate(handle, 1):
            if not line.strip():
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"{path}:{line_number}: invalid JSON: {exc}")
            records.append(record)
            if record.get("type") == "file":
                files[record["id"]] = record["path"]
            elif record.get("type") == "meta":
                meta = record
    if meta is None:
        raise ValueError(f"{path}: missing meta record")
    if 1 not in files:
        raise ValueError(f"{path}: missing file id 1")
    return {
        "path": artifact_relative_path(root, path),
        "meta": meta,
        "files": files,
        "records": records,
    }


def rewrite_record(record, program, files):
    rewritten = {"program": program}
    for key, value in record.items():
        if key == "type":
            continue
        if key in {"file", "path_file"}:
            if value in (0, None):
                value = None
            elif isinstance(value, int):
                if value not in files:
                    raise ValueError(f"{program}: unknown file id {value}")
                value = files[value]
        rewritten[key] = value
    return rewritten


def encode(record):
    return json.dumps(record, ensure_ascii=False, separators=(",", ":"))


def load_artifact_meta(path):
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            if not line.strip():
                continue
            record = json.loads(line)
            if record.get("type") == "meta":
                return record
    raise ValueError(f"{path}: missing meta record")


def build_index(artifacts, out):
    artifacts = Path(artifacts)
    out = Path(out)
    if not artifacts.is_dir():
        raise ValueError(f"artifact directory not found: {artifacts}")
    artifact_paths = sorted(path for path in artifacts.rglob("*.jsonl") if path.is_file())
    if not artifact_paths:
        raise ValueError(f"no .jsonl artifacts found under {artifacts}")

    entries = []
    for path in artifact_paths:
        meta = load_artifact_meta(path)
        entries.append((meta.get("program", ""), artifact_relative_path(artifacts, path), path))
    entries.sort()

    out.mkdir(parents=True, exist_ok=True)
    counts = {name[:-6]: 0 for name in RECORD_FILES.values()}
    counts["programs"] = 0

    handles = {}
    try:
        handles["programs"] = open(out / "programs.jsonl", "w", encoding="utf-8")
        for filename in RECORD_FILES.values():
            handles[filename[:-6]] = open(out / filename, "w", encoding="utf-8")

        for _sort_program, _sort_path, artifact_path in entries:
            item = load_artifact(artifact_path, artifacts)
            meta = item["meta"]
            program = meta["program"]
            files = item["files"]
            procedures = []
            proc_by_name = {}
            for record in item["records"]:
                if record.get("type") == "proc":
                    procedures.append(record)
                    proc_by_name.setdefault(record.get("name"), []).append(record)

            calls = [record for record in item["records"] if record.get("type") == "call"]
            copies = [record for record in item["records"] if record.get("type") == "copy"]
            dynamic_count = sum(1 for record in calls if str(record.get("target", "")).startswith("variable:"))
            program_row = {
                "program": program,
                "path": item["path"],
                "lines": meta.get("lines"),
                "bytes": meta.get("bytes"),
                "procedures": len(procedures),
                "unreachable_procedures": sum(1 for record in procedures if record.get("reach") == "none"),
                "static_calls": len(calls) - dynamic_count,
                "dynamic_calls": dynamic_count,
                "copy_events": len(copies),
                "unresolved_copies": sum(1 for record in copies if record.get("status") == "unresolved"),
            }
            handles["programs"].write(encode(program_row) + "\n")
            counts["programs"] += 1

            for record in item["records"]:
                record_type = record.get("type")
                filename = RECORD_FILES.get(record_type)
                if filename is None:
                    continue
                rewritten = rewrite_record(record, program, files)
                if record_type == "call":
                    target = str(record.get("target", ""))
                    rewritten["dynamic"] = target.startswith("variable:")
                    matches = proc_by_name.get(record.get("from"), [])
                    rewritten["from_reach"] = matches[0].get("reach") if len(matches) == 1 else None
                bucket = filename[:-6]
                handles[bucket].write(encode(rewritten) + "\n")
                counts[bucket] += 1
    finally:
        for handle in handles.values():
            handle.close()

    (out / "INDEX_GUIDE.md").write_text(GUIDE, encoding="utf-8")
    return counts

def build_parser():
    parser = argparse.ArgumentParser(description="Build a grep-friendly corpus index from Legible JSONL artifacts")
    parser.add_argument("--artifacts", required=True)
    parser.add_argument("--out", required=True)
    return parser


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        counts = build_index(args.artifacts, args.out)
    except (OSError, ValueError) as exc:
        print(f"index error: {exc}", file=sys.stderr)
        return 2
    rendered = " ".join(f"{key}={counts[key]}" for key in sorted(counts))
    print(f"index written to {args.out}: {rendered}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
