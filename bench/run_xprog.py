#!/usr/bin/env python3
"""Exploratory cross-program corpus benchmark harness."""
import argparse
import collections
import csv
import hashlib
import importlib.util
import json
from pathlib import Path
import shutil
import sys
import time

spec = importlib.util.spec_from_file_location("run_benchmark", Path(__file__).with_name("run_benchmark.py"))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

ROOT = Path(__file__).resolve().parents[1]
QUESTIONS = Path(__file__).with_name("xprog_questions.json")
CONDITIONS = ("raw", "index")
DEFAULT_MODEL = "swe-2-1-medium"
RUN_TIMEOUT_SECONDS = 2400


def load_questions(path=QUESTIONS):
    return bench.load_config(path)


def run_config(config):
    config = dict(config)
    config["devin_model_settings"] = {
        "model": DEFAULT_MODEL,
        "max_seconds_per_run": RUN_TIMEOUT_SECONDS,
    }
    return config


def build_prompt(config, condition):
    if condition == "raw":
        condition_text = (
            "Available materials: the full COBOL corpus is under cobol/, with copybooks under cobol/copy/. "
            "No precomputed Legible structural index is available in this condition."
        )
    elif condition == "index":
        condition_text = (
            "Available materials: the full COBOL corpus is under cobol/, with copybooks under cobol/copy/, "
            "and a precomputed Legible structural index is under legible-index/. The index format is documented in "
            "legible-index/INDEX_GUIDE.md. Prefer the index; use raw source only to confirm index facts or for facts "
            "the index lacks. The index is conservative static extraction, not compiler semantics."
        )
    else:
        raise bench.BenchmarkError(f"unknown condition {condition}")

    tasks = list(config["tasks"])
    sections = []
    for task in tasks:
        sections.append(
            f"Task {task['id']} ({task['points']} points)\n"
            f"  {task['question']}\n"
            f"  Required answer fields:\n{bench.task_fields_text(task)}"
        )
    task_json_shape = ", ".join(f'"{task["id"]}": {{...}}' for task in tasks)
    return f"""You are completing a controlled cross-program COBOL structural audit.

{condition_text}

Answer these tasks:
{chr(10).join(sections)}

Rules:
- Use exact COBOL program, procedure, copybook, file, and data-item names.
- Use integer source line numbers.
- Distinguish active code from comments.
- If a target or file is not statically knowable from the supplied materials, say it is unknown/variable/unresolved as appropriate. Never invent it.
- Do not use knowledge outside this run directory.
- Produce one JSON object whose top-level keys are exactly these task ids: {', '.join(task['id'] for task in tasks)}.
- The object shape is: {{{task_json_shape}}}
- Write that single JSON object to answer.json in the current directory.
- Do not include prose outside the JSON answer object.
"""


def prepare_one(questions_path, corpus, index, condition, replicate, workdir):
    config = load_questions(questions_path)
    workdir.mkdir(parents=True, exist_ok=False)
    shutil.copytree(corpus, workdir / "cobol")
    if condition == "index":
        shutil.copytree(index, workdir / "legible-index")

    prompt = build_prompt(config, condition)
    (workdir / "prompt.md").write_text(prompt, encoding="utf-8")
    questions_hash = bench.sha256_file(questions_path)
    meta = {
        "program": "ORCA",
        "condition": condition,
        "replicate": replicate,
        "questions_sha256": questions_hash,
        "config_sha256": questions_hash,
        "prompt_sha256": hashlib.sha256(prompt.encode("utf-8")).hexdigest(),
    }
    (workdir / "run_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")


def prepare(args):
    questions_path = QUESTIONS
    out = Path(args.out)
    corpus = Path(args.corpus).resolve()
    index = Path(args.index).resolve() if args.index else None
    if not corpus.is_dir():
        raise bench.BenchmarkError(f"corpus directory not found: {corpus}")
    if index is None or not index.is_dir():
        raise bench.BenchmarkError("prepare requires an existing index directory: --index INDEXDIR")
    if args.replicates < 1:
        raise bench.BenchmarkError("--replicates must be at least 1")

    marker = out / ".legible-xprog"
    if out.exists() and any(out.iterdir()):
        if not args.force or not marker.is_file():
            raise bench.BenchmarkError(f"output directory is not a prepared empty xprog directory: {out}; use a new directory or --force")
        shutil.rmtree(out)
    out.mkdir(parents=True, exist_ok=True)
    marker.write_text("legible xprog spike output\n", encoding="utf-8")

    for condition in CONDITIONS:
        for replicate in range(1, args.replicates + 1):
            prepare_one(questions_path, corpus, index, condition, replicate, out / condition / f"rep{replicate}")

    manifest = {
        "benchmark": "legible-xprog-spike",
        "version": load_questions(questions_path).get("version"),
        "created_unix": time.time(),
        "questions_sha256": bench.sha256_file(questions_path),
        "layout": "CONDITION/repN",
        "conditions": list(CONDITIONS),
        "replicates": args.replicates,
        "exploratory": True,
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    print(f"prepared xprog runs under {out}")


def run(args):
    config = run_config(load_questions())
    args.config = config
    args.program = []
    args.api_key_file = None
    args.agent_command = "{prompt_file}"
    bench.run_runs(args)


def grade(args):
    args.config = run_config(load_questions())
    bench.grade_all(args)


def row_for_run(workdir):
    meta = bench.load_run_meta(workdir)
    score_path = workdir / "score.json"
    if not score_path.is_file():
        return None
    score = json.loads(score_path.read_text(encoding="utf-8"))
    result_path = workdir / "run_result.json"
    result = json.loads(result_path.read_text(encoding="utf-8")) if result_path.is_file() else {}
    metrics = result.get("metrics") or {}
    input_tokens = metrics.get("input_tokens")
    cached_tokens = metrics.get("cached_tokens")
    task_scores = {
        task_id: task_score.get("score")
        for task_id, task_score in sorted((score.get("tasks") or {}).items())
    }
    return {
        "run": f"{meta['condition']}/rep{meta['replicate']}",
        "program": meta["program"],
        "condition": meta["condition"],
        "replicate": meta["replicate"],
        "earned": score["earned"],
        "possible": score["possible"],
        "normalized": score["normalized"],
        "parse_error": score.get("parse_error"),
        "infrastructure_error": result.get("error"),
        "input_tokens": input_tokens,
        "cached_tokens": cached_tokens,
        "noncached_input_tokens": (input_tokens - cached_tokens) if input_tokens is not None and cached_tokens is not None else None,
        "output_tokens": metrics.get("output_tokens"),
        "total_steps": metrics.get("total_steps"),
        "elapsed_seconds": result.get("elapsed_seconds"),
        "answer_written": result.get("answer_written"),
        "attempt": result.get("attempt"),
        "task_scores": task_scores,
    }


def report(args):
    out = Path(args.out)
    rows = []
    for workdir in bench.iter_run_dirs(out):
        row = row_for_run(workdir)
        if row is not None:
            rows.append(row)

    grouped = collections.defaultdict(list)
    for row in rows:
        if not row.get("infrastructure_error"):
            grouped[row["condition"]].append(row)

    conditions = {}
    metric_fields = [
        ("normalized", "accuracy_mean"),
        ("input_tokens", "input_tokens_mean"),
        ("noncached_input_tokens", "noncached_input_tokens_mean"),
        ("output_tokens", "output_tokens_mean"),
        ("total_steps", "total_steps_mean"),
        ("elapsed_seconds", "elapsed_seconds_mean"),
    ]
    condition_names = list(CONDITIONS) + sorted(set(grouped) - set(CONDITIONS))
    for condition in condition_names:
        group_rows = grouped.get(condition, [])
        summary = {"n": len(group_rows)}
        for field, label in metric_fields:
            summary[label] = bench.mean([row[field] for row in group_rows if row[field] is not None])
        conditions[condition] = summary

    per_task_scores = {row["run"]: row["task_scores"] for row in rows}
    summary = {
        "exploratory": True,
        "rows": rows,
        "conditions": conditions,
        "per_task_scores": per_task_scores,
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")

    task_ids = [task["id"] for task in load_questions()["tasks"]]
    fieldnames = [
        "run", "program", "condition", "replicate", "earned", "possible", "normalized",
        "input_tokens", "cached_tokens", "noncached_input_tokens", "output_tokens",
        "total_steps", "elapsed_seconds", "answer_written", "attempt", "infrastructure_error", "parse_error",
    ] + [f"task:{task_id}" for task_id in task_ids]
    with open(out / "summary.csv", "w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=fieldnames)
        writer.writeheader()
        for row in rows:
            flat = {key: row.get(key) for key in fieldnames if not key.startswith("task:")}
            for task_id in task_ids:
                flat[f"task:{task_id}"] = row["task_scores"].get(task_id)
            writer.writerow(flat)

    print(json.dumps({"conditions": conditions, "per_task_scores": per_task_scores}, indent=2))


def build_parser():
    parser = argparse.ArgumentParser(description="Run the exploratory cross-program Legible spike")
    sub = parser.add_subparsers(dest="command", required=True)

    prepare_parser = sub.add_parser("prepare")
    prepare_parser.add_argument("--out", required=True)
    prepare_parser.add_argument("--corpus", default=str(ROOT / "corpora" / "orca" / "cobol"))
    prepare_parser.add_argument("--index")
    prepare_parser.add_argument("--replicates", type=int, default=1)
    prepare_parser.add_argument("--force", action="store_true")
    prepare_parser.set_defaults(func=prepare)

    run_parser = sub.add_parser("run")
    run_parser.add_argument("--out", required=True)
    run_parser.add_argument("--runner", choices=["devin"], default="devin")
    run_parser.add_argument("--devin-bin")
    run_parser.add_argument("--devin-model")
    run_parser.add_argument("--condition", action="append", choices=CONDITIONS)
    run_parser.add_argument("--replicate", type=int, action="append")
    run_parser.add_argument("--overwrite", action="store_true")
    run_parser.set_defaults(func=run)

    grade_parser = sub.add_parser("grade")
    grade_parser.add_argument("--out", required=True)
    grade_parser.set_defaults(func=grade)

    report_parser = sub.add_parser("report")
    report_parser.add_argument("--out", required=True)
    report_parser.set_defaults(func=report)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.func(args)
    except bench.BenchmarkError as exc:
        print(f"xprog error: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
