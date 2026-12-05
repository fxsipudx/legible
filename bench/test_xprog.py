import importlib.util
import json
from pathlib import Path
import tempfile
import types
import unittest

spec = importlib.util.spec_from_file_location("run_xprog", Path(__file__).with_name("run_xprog.py"))
xprog = importlib.util.module_from_spec(spec)
spec.loader.exec_module(xprog)

index_spec = importlib.util.spec_from_file_location("build_xprog_index", Path(__file__).with_name("build_xprog_index.py"))
index_builder = importlib.util.module_from_spec(index_spec)
index_spec.loader.exec_module(index_builder)


def write_jsonl(path, records):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        for record in records:
            handle.write(json.dumps(record, separators=(",", ":")) + "\n")


def oracle_strings(config):
    values = []

    def walk(value):
        if isinstance(value, str):
            values.append(value)
        elif isinstance(value, list):
            for item in value:
                walk(item)
        elif isinstance(value, dict):
            for item in value.values():
                walk(item)

    for task in config["tasks"]:
        for check in task["checks"]:
            walk(check["expected"])
    return set(values)


class XprogTests(unittest.TestCase):
    def make_artifact(self, root):
        records = [
            {"type": "meta", "format": "legible/1", "program": "TESTP", "path": "corpus/sub/TESTP.CBL", "source_format": "fixed", "lines": 10, "expanded_lines": 12, "bytes": 100, "copybooks": 1, "reachability": "conservative-static"},
            {"type": "file", "id": 1, "path": "corpus/sub/TESTP.CBL"},
            {"type": "file", "id": 2, "path": "corpus/copy/EXAMPLE.INC"},
            {"type": "proc", "file": 1, "name": "MAIN-SEC", "kind": "section", "line": 2, "section": None, "reach": "entry", "terminal": None, "unconditional_goto": False},
            {"type": "proc", "file": 1, "name": "DEAD-SEC", "kind": "section", "line": 7, "section": None, "reach": "none", "terminal": None, "unconditional_goto": False},
            {"type": "proc", "file": 1, "name": "DUP", "kind": "paragraph", "line": 3, "section": "MAIN-SEC", "reach": "entry", "terminal": None, "unconditional_goto": False},
            {"type": "proc", "file": 1, "name": "DUP", "kind": "paragraph", "line": 8, "section": "DEAD-SEC", "reach": "none", "terminal": None, "unconditional_goto": False},
            {"type": "copy", "file": 1, "line": 1, "name": "EXAMPLE.INC", "status": "resolved", "path_file": 2, "depth": 0},
            {"type": "copy", "file": 1, "line": 9, "name": "MISSING", "status": "unresolved", "path_file": 0, "depth": 0},
            {"type": "call", "file": 1, "from": "MAIN-SEC", "target": "LITERAL", "line": 4},
            {"type": "call", "file": 1, "from": "DEAD-SEC", "target": "variable:TARGET-PG", "line": 8},
            {"type": "call", "file": 1, "from": "DUP", "target": "OTHER", "line": 5},
            {"type": "edge", "file": 1, "kind": "perform", "from": "MAIN-SEC", "to": "DUP", "qualifier": None, "line": 4, "resolution": "resolved"},
            {"type": "flow", "file": 1, "from": "MAIN-SEC", "op": "MOVE", "line": 5, "reads": ["A"], "writes": ["B"]},
            {"type": "diagnostic", "file": 1, "severity": "warning", "kind": "unresolved-copy", "line": 9, "target": "MISSING", "message": "COPY MISSING could not be resolved"},
            {"type": "stats", "procedures": 4, "reachable": 2, "unreachable": 2, "procedure_refs": 1, "external_calls": 3, "data_items": 2, "flows": 1, "copies": 2, "diagnostics": 1},
        ]
        write_jsonl(root / "sub" / "TESTP.CBL.jsonl", records)

    def test_index_builder_rewrites_fields_and_is_deterministic(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            artifacts = root / "artifacts"
            self.make_artifact(artifacts)
            out1 = root / "index1"
            out2 = root / "index2"
            counts = index_builder.build_index(artifacts, out1)
            index_builder.build_index(artifacts, out2)

            self.assertEqual(counts["programs"], 1)
            names = ["programs.jsonl", "calls.jsonl", "copies.jsonl", "procedures.jsonl", "edges.jsonl", "flows.jsonl", "diagnostics.jsonl", "INDEX_GUIDE.md"]
            for name in names:
                self.assertEqual((out1 / name).read_bytes(), (out2 / name).read_bytes(), name)

            program = json.loads((out1 / "programs.jsonl").read_text().splitlines()[0])
            self.assertEqual(program["program"], "TESTP")
            self.assertEqual(program["path"], "sub/TESTP.CBL")
            self.assertEqual(program["procedures"], 4)
            self.assertEqual(program["unreachable_procedures"], 2)
            self.assertEqual(program["static_calls"], 2)
            self.assertEqual(program["dynamic_calls"], 1)
            self.assertEqual(program["copy_events"], 2)
            self.assertEqual(program["unresolved_copies"], 1)

            calls = [json.loads(line) for line in (out1 / "calls.jsonl").read_text().splitlines()]
            self.assertEqual(list(calls[0])[0], "program")
            self.assertNotIn("type", calls[0])
            self.assertEqual(calls[0]["file"], "corpus/sub/TESTP.CBL")
            self.assertFalse(calls[0]["dynamic"])
            self.assertEqual(calls[0]["from_reach"], "entry")
            self.assertTrue(calls[1]["dynamic"])
            self.assertEqual(calls[1]["from_reach"], "none")
            self.assertIsNone(calls[2]["from_reach"])

            copies = [json.loads(line) for line in (out1 / "copies.jsonl").read_text().splitlines()]
            self.assertEqual(copies[0]["path_file"], "corpus/copy/EXAMPLE.INC")
            self.assertIsNone(copies[1]["path_file"])
            procedure = json.loads((out1 / "procedures.jsonl").read_text().splitlines()[0])
            self.assertEqual(procedure["file"], "corpus/sub/TESTP.CBL")

    def test_prompt_has_task_ids_and_no_oracle_values(self):
        config = xprog.load_questions()
        expected_strings = oracle_strings(config)
        for condition in ("raw", "index"):
            prompt = xprog.build_prompt(config, condition)
            for task in config["tasks"]:
                self.assertIn(task["id"], prompt)
            for value in expected_strings:
                self.assertNotIn(value, prompt)
            self.assertIn("answer.json", prompt)

    def test_oracle_answer_grades_full_and_empty_grades_zero(self):
        config = xprog.load_questions()
        answers = {}
        for task in config["tasks"]:
            answers[task["id"]] = {check["path"]: check["expected"] for check in task["checks"]}
        result = xprog.bench.grade_answers(config, "ORCA", answers)
        self.assertEqual(result["earned"], 30)
        self.assertEqual(result["possible"], 30)
        empty = xprog.bench.grade_answers(config, "ORCA", {})
        self.assertEqual(empty["earned"], 0)
        self.assertEqual(empty["possible"], 30)

    def test_prepare_creates_raw_and_index_layouts(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            corpus = root / "corpus"
            (corpus / "sub").mkdir(parents=True)
            (corpus / "copy").mkdir()
            (corpus / "sub" / "TESTP.CBL").write_text("       IDENTIFICATION DIVISION.\n", encoding="utf-8")
            (corpus / "copy" / "EXAMPLE.INC").write_text("       01 X PIC X.\n", encoding="utf-8")
            index = root / "index"
            index.mkdir()
            (index / "INDEX_GUIDE.md").write_text("guide\n", encoding="utf-8")
            (index / "programs.jsonl").write_text("{}\n", encoding="utf-8")
            out = root / "prepared"

            xprog.prepare(types.SimpleNamespace(out=str(out), corpus=str(corpus), index=str(index), replicates=1, force=False))

            for condition in ("raw", "index"):
                run_dir = out / condition / "rep1"
                self.assertTrue((run_dir / "cobol" / "sub" / "TESTP.CBL").is_file())
                self.assertTrue((run_dir / "cobol" / "copy" / "EXAMPLE.INC").is_file())
                self.assertTrue((run_dir / "prompt.md").is_file())
                meta = xprog.bench.load_run_meta(run_dir)
                self.assertEqual(meta["program"], "ORCA")
                self.assertEqual(meta["condition"], condition)
                self.assertEqual(meta["replicate"], 1)
                self.assertEqual(meta["questions_sha256"], xprog.bench.sha256_file(xprog.QUESTIONS))
                self.assertEqual(meta["prompt_sha256"], xprog.bench.sha256_file(run_dir / "prompt.md"))
            self.assertFalse((out / "raw" / "rep1" / "legible-index").exists())
            self.assertTrue((out / "index" / "rep1" / "legible-index" / "INDEX_GUIDE.md").is_file())
            self.assertEqual(len(list(xprog.bench.iter_run_dirs(out))), 2)


if __name__ == "__main__":
    unittest.main()
