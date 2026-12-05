import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location("run_benchmark", Path(__file__).with_name("run_benchmark.py"))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)


class BenchmarkTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.config = bench.load_config()

    def test_config_is_internally_consistent(self):
        self.assertEqual(len(self.config["tasks"]), 8)
        self.assertEqual(sum(task["points"] for task in self.config["tasks"]), 23)
        self.assertEqual(self.config["design"]["conditions"], ["raw", "full", "select"])

    def test_weighted_set_exact(self):
        score, detail = bench.score_weighted_set(
            [{"line": 1, "value": "A"}, {"line": 2, "value": "B"}],
            [{"line": 2, "value": "B"}, {"line": 1, "value": "A"}],
            2,
        )
        self.assertEqual(score, 2)
        self.assertEqual(detail["correct"], 2)
        self.assertEqual(detail["extra"], 0)

    def test_weighted_set_partial_and_extra_penalty(self):
        score, detail = bench.score_weighted_set(["A", "X"], ["A", "B"], 2)
        self.assertEqual(score, 0)
        self.assertEqual(detail["correct"], 1)
        self.assertEqual(detail["extra"], 1)

    def test_grade_missing_answers_is_zero(self):
        result = bench.grade_answers(self.config, "ORCBUPMAIN", {})
        self.assertEqual(result["earned"], 0)
        self.assertEqual(result["possible"], 6)
        self.assertEqual(result["normalized"], 0)

    def test_grade_strict_types(self):
        answers = {
            "bupmain_dynamic_call": {
                "target_kind": "variable",
                "target": "WRK-PROGRAM-ID",
                "line": "104",
            },
            "bupmain_entry_performs": {
                "targets": ["100-INIT-SEC", "200-MAIN-SEC", "300-END-SEC"]
            },
        }
        result = bench.grade_answers(self.config, "ORCBUPMAIN", answers)
        self.assertEqual(result["earned"], 5)

    def test_prompt_does_not_leak_oracle_only_answers(self):
        prompt = bench.build_prompt(self.config, "ORCGM01", "raw")
        for leaked in ["ORCDBMAIN", "3102-BGCOLORS-INIT-SEC", "DBCLOSECURSOR", "31O-SPASET-EXT"]:
            self.assertNotIn(leaked, prompt)

    def test_safe_path_rejects_escape(self):
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(bench.BenchmarkError):
                bench.resolve_safe(Path(tmp), "../outside")

    def test_decode_euc_jp(self):
        text, encoding = bench.decode_bytes("日本語".encode("euc_jp"))
        self.assertEqual(text, "日本語")
        self.assertEqual(encoding, "euc_jp")

    def test_write_answer_tool_writes_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            output, is_error, extra = bench.write_answer_tool(Path(tmp), {"answers": {"x": 1}})
            self.assertFalse(is_error)
            self.assertTrue(extra["written"])
            self.assertEqual(json.loads((Path(tmp) / "answer.json").read_text()), {"x": 1})
            self.assertIn("accepted", output)

    def test_write_answer_tool_rejects_wrong_top_level_tasks(self):
        with tempfile.TemporaryDirectory() as tmp:
            output, is_error, extra = bench.write_answer_tool(
                Path(tmp), {"answers": {"x": 1}}, ["x", "y"]
            )
            self.assertTrue(is_error)
            self.assertFalse(extra["written"])
            self.assertIn("missing", output)
            self.assertFalse((Path(tmp) / "answer.json").exists())


if __name__ == "__main__":
    unittest.main()
