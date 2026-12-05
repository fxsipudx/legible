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

    def test_v2_config_is_internally_consistent(self):
        path = Path(__file__).with_name("benchmark_v2.json")
        if not path.is_file():
            self.skipTest("benchmark v2 config not present")
        config = bench.load_config(path)
        self.assertEqual(len(config["tasks"]), 19)
        self.assertEqual(config["design"]["programs"], ["ORCGKT02", "ORCGS02", "ORCGKT01"])
        self.assertEqual(config["design"]["replicates"], 3)
        self.assertFalse(config["design"]["decision_thresholds"]["compare_select_to_full"])
        for program in config["programs"]:
            prompt = bench.build_prompt(config, program, "raw")
            for leaked in ["45051-YAKFTN-MAESET-SEC", "910-DBABORT-SEC", "32011-SRYACT-HEN1-SEC", "WRK-SEIKYU-PG", "51O-GSRAUTH-EXT"]:
                self.assertNotIn(leaked, prompt)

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


    def test_extract_atif_metrics_final_totals_and_activity(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "transcript.atif.json"
            path.write_text(json.dumps({
                "schema_version": "ATIF-v1.8",
                "steps": [
                    {
                        "source": "agent",
                        "message": "",
                        "metrics": {"prompt_tokens": 10, "completion_tokens": 2},
                        "tool_calls": [
                            {"tool_call_id": "1", "function_name": "read", "arguments": {"path": "legible/ORCGM01.legible"}},
                            {"tool_call_id": "2", "function_name": "exec", "arguments": {"command": "./tools/legible src/ORCGM01.CBL --select summary"}},
                        ],
                    }
                ],
                "final_metrics": {"total_prompt_tokens": 10, "total_completion_tokens": 2, "total_cached_tokens": 3, "total_cost_usd": 0.01},
            }))
            metrics = bench.extract_atif_metrics(path)
            self.assertEqual(metrics["input_tokens"], 10)
            self.assertEqual(metrics["output_tokens"], 2)
            self.assertEqual(metrics["cached_tokens"], 3)
            self.assertEqual(metrics["cost_usd"], 0.01)
            self.assertTrue(metrics["artifact_opened"])
            self.assertTrue(metrics["legible_used"])
            self.assertEqual(metrics["tool_calls"], {"read": 1, "exec": 1})

    def test_extract_atif_metrics_sums_steps_without_final(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "transcript.atif.json"
            path.write_text(json.dumps({
                "schema_version": "ATIF-v1.8",
                "steps": [
                    {"source": "agent", "message": "", "metrics": {"prompt_tokens": 10, "completion_tokens": 2}},
                    {"source": "agent", "message": "", "metrics": {"prompt_tokens": 20, "completion_tokens": 3}},
                ],
            }))
            metrics = bench.extract_atif_metrics(path)
            self.assertEqual(metrics["input_tokens"], 30)
            self.assertEqual(metrics["output_tokens"], 5)

    def test_devin_config_isolated_and_disables_imports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            workspace = root / "workspace"
            workspace.mkdir()
            out = root / "benchmark-output"
            out.mkdir()
            config_path = root / "config.json"
            bench.write_devin_config(config_path, workspace, out)
            config = json.loads(config_path.read_text())
            self.assertFalse(config["subagents_enabled"])
            self.assertTrue(all(value is False for value in config["read_config_from"].values()))
            self.assertIn(f"Read({bench.ROOT}/**)", config["permissions"]["deny"])
            self.assertIn(f"Read({out.resolve()}/**)", config["permissions"]["deny"])
            self.assertIn(f"Write({workspace.resolve()}/**)", config["permissions"]["allow"])
            self.assertEqual(config["sandbox"]["allowed_domains"], ["invalid.invalid"])
            self.assertIn("webfetch", config["permissions"]["deny"])
            self.assertIn("web_search", config["permissions"]["deny"])


    def test_run_devin_with_fake_cli_copies_outputs_and_extracts_metrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fake = root / "devin"
            fake.write_text("""#!/bin/sh
if [ "$1" = auth ]; then echo 'Logged in'; exit 0; fi
if [ "$1" = models ]; then echo '[{"id":"swe-2-1-medium"}]'; exit 0; fi
if [ "$1" = version ]; then echo 'devin test-version'; exit 0; fi
export_path=
while [ $# -gt 0 ]; do
  if [ "$1" = --export ]; then shift; export_path="$1"; fi
  shift || break
done
printf '{"x": 1}\n' > answer.json
cat > "$export_path" <<'EOF'
{"schema_version":"ATIF-v1.8","agent":{"name":"devin","version":"test","model_name":"swe-2-1-medium"},"steps":[{"source":"agent","message":"","metrics":{"prompt_tokens":7,"completion_tokens":3},"tool_calls":[{"tool_call_id":"1","function_name":"exec","arguments":{"command":"./tools/legible src/X.CBL --select summary"}}]}]}
EOF
exit 0
""")
            fake.chmod(0o755)
            workdir = root / "original-run"
            workdir.mkdir()
            (workdir / "prompt.md").write_text("test prompt")
            output_root = root / "bench-out"
            output_root.mkdir()
            config = {"devin_model_settings": {"model": "swe-2-1-medium", "max_seconds_per_run": 5}}
            result = bench.run_devin(config, workdir, output_root, str(fake))
            self.assertEqual(result["exit_status"], 0)
            self.assertEqual(result["devin_version"], "devin test-version")
            self.assertTrue(result["answer_written"])
            self.assertEqual(json.loads((workdir / "answer.json").read_text()), {"x": 1})
            self.assertTrue((workdir / "transcript.atif.json").is_file())
            self.assertEqual(result["metrics"]["input_tokens"], 7)
            self.assertEqual(result["metrics"]["output_tokens"], 3)
            self.assertEqual(result["metrics"]["served_model_names"], ["swe-2-1-medium"])
            self.assertTrue(result["metrics"]["legible_used"])
            self.assertEqual(result["metrics"]["security_audit"]["web_tool_calls"], 0)


if __name__ == "__main__":
    unittest.main()
