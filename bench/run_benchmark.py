#!/usr/bin/env python3
import argparse
import collections
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_CONFIG = Path(__file__).with_name("benchmark.json")


class BenchmarkError(Exception):
    pass


def load_config(path=DEFAULT_CONFIG):
    if isinstance(path, dict):
        config = path
    else:
        with open(path, encoding="utf-8") as handle:
            config = json.load(handle)
    validate_config(config)
    return config


def validate_config(config):
    ids = set()
    for task in config["tasks"]:
        if task["id"] in ids:
            raise BenchmarkError(f"duplicate task id {task['id']}")
        ids.add(task["id"])
        check_points = sum(check["points"] for check in task["checks"])
        if abs(check_points - task["points"]) > 1e-9:
            raise BenchmarkError(f"task {task['id']} points do not match checks")
        programs = config.get("programs")
        if programs is not None and task["program"] not in programs:
            raise BenchmarkError(f"task {task['id']} has unknown program")


def config_hash(config):
    encoded = json.dumps(config, sort_keys=True, separators=(",", ":")).encode()
    return hashlib.sha256(encoded).hexdigest()


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def source_path(config, corpus, program):
    return Path(corpus) / config["programs"][program]["source"]


def copy_path(config, corpus, program):
    return Path(corpus) / config["programs"][program]["copy_path"]


def run_command_json(command, cwd=None):
    result = subprocess.run(
        command,
        cwd=cwd,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if result.returncode != 0:
        raise BenchmarkError(f"command failed: {' '.join(command)}\n{result.stderr}")
    return result.stdout


def copybook_paths(config, corpus, program, legible):
    src = source_path(config, corpus, program)
    copies = copy_path(config, corpus, program)
    output = run_command_json([
        str(legible),
        str(src),
        "--copy-path",
        str(copies),
        "--select",
        "copies",
        "--format",
        "jsonl",
    ])
    files = {}
    events = []
    for line in output.splitlines():
        obj = json.loads(line)
        if obj.get("type") == "file":
            files[obj["id"]] = obj["path"]
        elif obj.get("type") == "copy":
            events.append(obj)
    paths = []
    seen = set()
    for event in events:
        path_id = event.get("path_file") or 0
        if path_id and str(event.get("status", "")).startswith("resolved"):
            path = files[path_id]
            if path not in seen:
                seen.add(path)
                paths.append(Path(path))
    return paths


def task_fields_text(task):
    return "\n".join(f"    {name}: {meaning}" for name, meaning in task["fields"].items())


def build_prompt(config, program, condition):
    tasks = [task for task in config["tasks"] if task["program"] == program]
    condition_text = {
        "raw": (
            "Available materials: the COBOL source under src/ and the supplied copybooks under copybooks/. "
            "No Legible binary or structural artifact is available in this condition."
        ),
        "full": (
            "Available materials: the COBOL source under src/, supplied copybooks under copybooks/, and a full Legible structural artifact under legible/. "
            "You may inspect the artifact and source as needed."
        ),
        "select": (
            "Available materials: the COBOL source under src/, supplied copybooks under copybooks/, a Legible binary at tools/legible, and usage instructions in LEGIBLE_SKILL.md. "
            "Use selective Legible queries when they help; no full pregenerated structural artifact is supplied."
        ),
    }[condition]
    sections = []
    for task in tasks:
        sections.append(
            f"Task {task['id']} ({task['points']} points)\n"
            f"  {task['question']}\n"
            f"  Required answer fields:\n{task_fields_text(task)}"
        )
    task_json_shape = ", ".join(f'"{task["id"]}": {{...}}' for task in tasks)
    return f"""You are completing a controlled COBOL structural audit.

{condition_text}

Answer these tasks:
{chr(10).join(sections)}

Rules:
- Use exact COBOL names and integer source line numbers.
- Distinguish active code from comments.
- If a target or file is not statically knowable from the supplied materials, say it is unknown/variable/unresolved as appropriate. Never invent it.
- Do not use knowledge outside this run directory.
- Produce one JSON object whose top-level keys are exactly these task ids: {', '.join(task['id'] for task in tasks)}.
- The object shape is: {{{task_json_shape}}}
- If the write_answer tool is available, submit the object by calling write_answer. If you are instead running in a shell workspace without that tool, write the same JSON object to answer.json in the current directory; use a shell command if direct file editing is unavailable.
- Do not include prose outside the JSON answer object.
"""


def safe_copy(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)


def prepare_one(config, corpus, legible, program, condition, replicate, workdir):
    source = source_path(config, corpus, program)
    workdir.mkdir(parents=True, exist_ok=False)
    (workdir / "src").mkdir()
    (workdir / "copybooks").mkdir()
    safe_copy(source, workdir / "src" / source.name)

    seen_names = set()
    copybook_hashes = {}
    for path in copybook_paths(config, corpus, program, legible):
        if path.name in seen_names:
            raise BenchmarkError(f"copybook basename collision for {path.name}")
        seen_names.add(path.name)
        destination = workdir / "copybooks" / path.name
        safe_copy(path, destination)
        copybook_hashes[path.name] = sha256_file(destination)

    if condition == "full":
        (workdir / "legible").mkdir()
        artifact = workdir / "legible" / f"{program}.legible"
        result = subprocess.run(
            [
                str(legible),
                f"src/{source.name}",
                "--copy-path",
                "copybooks",
                "--out",
                str(artifact),
            ],
            cwd=workdir,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            check=False,
        )
        if result.returncode != 0:
            raise BenchmarkError(f"could not generate full artifact for {program}: {result.stderr}")
    elif condition == "select":
        safe_copy(legible, workdir / "tools" / "legible")
        skill = ROOT / ".devin" / "skills" / "legible" / "SKILL.md"
        safe_copy(skill, workdir / "LEGIBLE_SKILL.md")

    prompt = build_prompt(config, program, condition)
    (workdir / "prompt.md").write_text(prompt, encoding="utf-8")
    meta = {
        "program": program,
        "condition": condition,
        "replicate": replicate,
        "config_sha256": config_hash(config),
        "prompt_sha256": hashlib.sha256(prompt.encode()).hexdigest(),
        "source_sha256": sha256_file(workdir / "src" / source.name),
        "copybook_sha256": copybook_hashes,
    }
    (workdir / "run_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")


def prepare(args):
    config = load_config(args.config)
    out = Path(args.out)
    legible = Path(args.legible).resolve()
    corpus = Path(args.corpus).resolve()
    if not legible.is_file():
        raise BenchmarkError(f"legible binary not found: {legible}")
    marker = out / ".legible-bench"
    if out.exists() and any(out.iterdir()):
        if not args.force or not marker.is_file():
            raise BenchmarkError(f"output directory is not a prepared empty benchmark directory: {out}; use a new directory")
        shutil.rmtree(out)
    out.mkdir(parents=True, exist_ok=True)
    marker.write_text("legible benchmark output\n", encoding="utf-8")

    for program in config["design"]["programs"]:
        for condition in config["design"]["conditions"]:
            for replicate in range(1, config["design"]["replicates"] + 1):
                workdir = out / program / condition / f"rep{replicate}"
                prepare_one(config, corpus, legible, program, condition, replicate, workdir)

    manifest = {
        "benchmark": config["name"],
        "version": config["version"],
        "created_unix": time.time(),
        "config_sha256": config_hash(config),
        "layout": "PROGRAM/CONDITION/repN",
    }
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    print(f"prepared benchmark runs under {out}")


def decode_bytes(data):
    for encoding in ("utf-8", "euc_jp", "shift_jis"):
        try:
            return data.decode(encoding), encoding
        except UnicodeDecodeError:
            pass
    return data.decode("utf-8", "replace"), "utf-8-replace"


def resolve_safe(root, relative):
    if os.path.isabs(relative):
        raise BenchmarkError("absolute paths are not allowed")
    root_real = root.resolve()
    candidate = (root_real / relative).resolve()
    if candidate != root_real and root_real not in candidate.parents:
        raise BenchmarkError("path escapes run directory")
    return candidate


def read_file_tool(root, args):
    path = resolve_safe(root, args.get("path", ""))
    if not path.is_file():
        return f"error: not a file: {args.get('path')}", True, {}
    data = path.read_bytes()
    text, encoding = decode_bytes(data)
    lines = text.splitlines()
    start = max(1, int(args.get("start_line", 1)))
    max_lines = min(300, max(1, int(args.get("max_lines", 200))))
    end = args.get("end_line")
    end = min(len(lines), int(end)) if end is not None else min(len(lines), start + max_lines - 1)
    if start > len(lines):
        body = ""
    else:
        body = "\n".join(
            f"{number:05d}: {lines[number - 1]}" for number in range(start, end + 1)
        )
    rendered = (
        f"file={path.relative_to(root)} lines={start}-{end} total_lines={len(lines)} encoding={encoding}\n{body}"
    )
    encoded = rendered.encode("utf-8")
    truncated = False
    if len(encoded) > 24000:
        encoded = encoded[:24000]
        truncated = True
    rendered = encoded.decode("utf-8", "replace")
    if truncated:
        rendered += "\n[truncated by benchmark harness]"
    return rendered, False, {"path": str(path.relative_to(root))}


def iter_candidate_files(root, base):
    if base.is_file():
        yield base
        return
    if not base.is_dir():
        return
    for path in sorted(base.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(root).as_posix()
        if rel in {"answer.json", "run_result.json", "transcript.json", "score.json"}:
            continue
        if rel == "tools/legible":
            continue
        if path.stat().st_size > 2_000_000:
            continue
        yield path


def search_text_tool(root, args):
    query = args.get("query", "")
    if not query:
        return "error: query is required", True, {}
    base = resolve_safe(root, args.get("path", "."))
    if not base.exists():
        return f"error: path not found: {args.get('path')}", True, {}
    case_sensitive = bool(args.get("case_sensitive", True))
    max_results = min(100, max(1, int(args.get("max_results", 50))))
    needle = query if case_sensitive else query.lower()
    matches = []
    files = set()
    for path in iter_candidate_files(root, base):
        try:
            text, _encoding = decode_bytes(path.read_bytes())
        except OSError:
            continue
        for number, line in enumerate(text.splitlines(), 1):
            haystack = line if case_sensitive else line.lower()
            if needle in haystack:
                rel = path.relative_to(root).as_posix()
                files.add(rel)
                matches.append(f"{rel}:{number}:{line.rstrip()}")
                if len(matches) >= max_results:
                    break
        if len(matches) >= max_results:
            break
    header = f"matches={len(matches)} truncated={len(matches) >= max_results}"
    return header + "\n" + "\n".join(matches), False, {"files": sorted(files)}


def run_legible_tool(root, program, args):
    binary = root / "tools" / "legible"
    if not binary.is_file():
        return "error: tools/legible is not available in this condition", True, {}
    select = args.get("select", "summary")
    fmt = args.get("format", "text")
    if fmt not in {"text", "jsonl"}:
        return "error: format must be text or jsonl", True, {}
    sources = list((root / "src").glob("*.CBL")) + list((root / "src").glob("*.cbl"))
    if not sources:
        return "error: no source file found", True, {}
    command = [
        str(binary),
        f"src/{sources[0].name}",
        "--copy-path",
        "copybooks",
        "--select",
        str(select),
        "--format",
        fmt,
    ]
    result = subprocess.run(
        command,
        cwd=root,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=15,
        check=False,
    )
    output = result.stdout if result.returncode == 0 else result.stderr.decode("utf-8", "replace")
    if isinstance(output, bytes):
        output = output.decode("utf-8", "replace")
    encoded = output.encode("utf-8")
    truncated = len(encoded) > 24000
    if truncated:
        output = encoded[:24000].decode("utf-8", "replace") + "\n[truncated by benchmark harness]"
    if result.returncode != 0:
        return output, True, {}
    return output, False, {"program": program, "select": str(select)}


def write_answer_tool(root, args, expected_task_ids=None):
    answers = args.get("answers")
    if not isinstance(answers, dict):
        return "error: answers must be a JSON object", True, {"written": False}
    if expected_task_ids is not None:
        expected = set(expected_task_ids)
        actual = set(answers)
        if actual != expected:
            missing = sorted(expected - actual)
            extra = sorted(actual - expected)
            return f"error: top-level task ids must exactly match; missing={missing} extra={extra}", True, {"written": False}
    try:
        encoded = json.dumps(answers, ensure_ascii=False, indent=2, sort_keys=True)
    except (TypeError, ValueError) as exc:
        return f"error: answers are not JSON serializable: {exc}", True, {"written": False}
    (root / "answer.json").write_text(encoded + "\n", encoding="utf-8")
    return "answer accepted", False, {"written": True}


def execute_tool(root, program, condition, name, args, expected_task_ids=None):
    root = Path(root).resolve()
    try:
        if name == "list_files":
            base = resolve_safe(root, args.get("path", "."))
            files = [path.relative_to(root).as_posix() for path in iter_candidate_files(root, base)]
            if len(files) > 500:
                files = files[:500] + ["[truncated]"]
            return "\n".join(files), False, {"files": files}
        if name == "read_file":
            return read_file_tool(root, args)
        if name == "search_text":
            return search_text_tool(root, args)
        if name == "run_legible" and condition == "select":
            return run_legible_tool(root, program, args)
        if name == "write_answer":
            return write_answer_tool(root, args, expected_task_ids)
        return f"error: unknown or unavailable tool {name}", True, {}
    except (BenchmarkError, OSError, ValueError, subprocess.TimeoutExpired) as exc:
        return f"error: {exc}", True, {}


def tool_schemas(condition):
    tools = [
        {
            "name": "list_files",
            "description": "List files in the isolated run directory. Input path is optional and relative.",
            "input_schema": {
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": [],
            },
        },
        {
            "name": "read_file",
            "description": "Read a line-numbered slice of a text file. Paths are relative to the run directory.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "start_line": {"type": "integer"},
                    "end_line": {"type": "integer"},
                    "max_lines": {"type": "integer"},
                },
                "required": ["path"],
            },
        },
        {
            "name": "search_text",
            "description": "Search literal text in supplied source/copybook/artifact files and return matching lines.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "path": {"type": "string"},
                    "case_sensitive": {"type": "boolean"},
                    "max_results": {"type": "integer"},
                },
                "required": ["query"],
            },
        },
        {
            "name": "write_answer",
            "description": "Submit the final benchmark answer. The answers argument must be one JSON object keyed by task id.",
            "input_schema": {
                "type": "object",
                "properties": {"answers": {"type": "object"}},
                "required": ["answers"],
            },
        },
    ]
    if condition == "select":
        tools.insert(3, {
            "name": "run_legible",
            "description": "Run the selective Legible structural extractor for this program. Use selectors such as summary, procedures, proc:NAME, callers:NAME, callees:NAME, flow:SYMBOL, copies, diagnostics, or calls.",
            "input_schema": {
                "type": "object",
                "properties": {
                    "select": {"type": "string"},
                    "format": {"type": "string", "enum": ["text", "jsonl"]},
                },
                "required": [],
            },
        })
    return tools


def anthropic_request(api_key, settings, system, messages, tools):
    payload = {
        "model": settings["model"],
        "max_tokens": settings["max_tokens_per_step"],
        "temperature": settings["temperature"],
        "system": system,
        "tools": tools,
        "messages": messages,
    }
    data = json.dumps(payload).encode("utf-8")
    last_error = None
    for attempt in range(4):
        request = urllib.request.Request(
            "https://api.anthropic.com/v1/messages",
            data=data,
            method="POST",
            headers={
                "content-type": "application/json",
                "x-api-key": api_key,
                "anthropic-version": settings["anthropic_version"],
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=180) as response:
                return json.loads(response.read().decode("utf-8"))
        except urllib.error.HTTPError as exc:
            body = exc.read().decode("utf-8", "replace")
            last_error = f"HTTP {exc.code}: {body}"
            if exc.code not in {429, 500, 502, 503, 529}:
                break
        except (urllib.error.URLError, TimeoutError) as exc:
            last_error = str(exc)
        time.sleep(2 ** attempt)
    raise BenchmarkError(f"Anthropic API request failed: {last_error}")


def merge_metrics(metrics, usage):
    metrics["input_tokens"] += usage.get("input_tokens", 0)
    metrics["output_tokens"] += usage.get("output_tokens", 0)
    metrics["cache_creation_input_tokens"] += usage.get("cache_creation_input_tokens", 0)
    metrics["cache_read_input_tokens"] += usage.get("cache_read_input_tokens", 0)


def load_anthropic_key(api_key_file=None):
    api_key = os.environ.get("ANTHROPIC_API_KEY")
    key_path = api_key_file or os.environ.get("ANTHROPIC_API_KEY_FILE")
    if not api_key and key_path:
        try:
            api_key = Path(key_path).read_text(encoding="utf-8").strip()
        except OSError as exc:
            raise BenchmarkError(f"could not read Anthropic API key file: {exc}")
    if not api_key:
        raise BenchmarkError("ANTHROPIC_API_KEY is not set and no readable API key file was supplied")
    return api_key


def run_anthropic(config, workdir, program, condition, api_key_file=None):
    settings = config["model_settings"]
    api_key = load_anthropic_key(api_key_file)
    prompt = (workdir / "prompt.md").read_text(encoding="utf-8")
    system = (
        "You are a careful software-engineering agent inside a controlled benchmark. "
        "Use only the supplied tools and run directory. Be concise. Finish by calling write_answer."
    )
    messages = [{"role": "user", "content": prompt}]
    tools = tool_schemas(condition)
    metrics = {
        "input_tokens": 0,
        "output_tokens": 0,
        "cache_creation_input_tokens": 0,
        "cache_read_input_tokens": 0,
        "tool_result_bytes": 0,
        "tool_calls": collections.Counter(),
        "files_read": set(),
        "files_matched": set(),
        "legible_queries": [],
        "artifact_opened": False,
        "legible_used": False,
        "api_steps": 0,
    }
    transcript = []
    started = time.time()
    answer_written = False
    stop_reason = "max_steps"
    consecutive_no_tool = 0
    expected_task_ids = [task["id"] for task in config["tasks"] if task["program"] == program]

    for _step in range(settings["max_steps"]):
        if time.time() - started > settings.get("max_seconds_per_run", 1200):
            raise BenchmarkError("benchmark run exceeded max_seconds_per_run")
        response = anthropic_request(api_key, settings, system, messages, tools)
        metrics["api_steps"] += 1
        usage = response.get("usage", {})
        merge_metrics(metrics, usage)
        content = response.get("content", [])
        transcript.append({"type": "assistant", "content": content, "usage": usage})
        messages.append({"role": "assistant", "content": content})
        tool_uses = [block for block in content if block.get("type") == "tool_use"]
        if not tool_uses:
            consecutive_no_tool += 1
            if consecutive_no_tool >= 2:
                stop_reason = "no_tool_use"
                break
            messages.append({
                "role": "user",
                "content": "Continue the task. Use tools as needed, and finish by calling write_answer.",
            })
            continue
        consecutive_no_tool = 0

        tool_results = []
        for tool_use in tool_uses:
            name = tool_use.get("name", "")
            args = tool_use.get("input") or {}
            output, is_error, extra = execute_tool(workdir, program, condition, name, args, expected_task_ids)
            encoded_len = len(output.encode("utf-8"))
            metrics["tool_result_bytes"] += encoded_len
            metrics["tool_calls"][name] += 1
            if name == "read_file" and extra.get("path"):
                metrics["files_read"].add(extra["path"])
                if extra["path"].startswith("legible/"):
                    metrics["artifact_opened"] = True
            if name == "search_text":
                for path in extra.get("files", []):
                    metrics["files_matched"].add(path)
                    if path.startswith("legible/"):
                        metrics["artifact_opened"] = True
            if name == "run_legible":
                metrics["legible_used"] = not is_error
                metrics["legible_queries"].append(str(args.get("select", "summary")))
            if name == "write_answer" and extra.get("written"):
                answer_written = True
            transcript.append({
                "type": "tool",
                "name": name,
                "input": args,
                "output": output,
                "is_error": is_error,
                "bytes": encoded_len,
            })
            tool_results.append({
                "type": "tool_result",
                "tool_use_id": tool_use.get("id"),
                "content": output,
                "is_error": is_error,
            })
        messages.append({"role": "user", "content": tool_results})
        if answer_written:
            stop_reason = "answer_written"
            break

    elapsed = time.time() - started
    serial_metrics = dict(metrics)
    serial_metrics["tool_calls"] = dict(metrics["tool_calls"])
    serial_metrics["files_read"] = sorted(metrics["files_read"])
    serial_metrics["files_matched"] = sorted(metrics["files_matched"])
    result = {
        "runner": "anthropic",
        "model": settings["model"],
        "answer_written": answer_written,
        "stop_reason": stop_reason,
        "elapsed_seconds": elapsed,
        "metrics": serial_metrics,
    }
    (workdir / "transcript.json").write_text(json.dumps(transcript, ensure_ascii=False, indent=2), encoding="utf-8")
    return result


def run_shell_command(workdir, template):
    prompt_file = workdir / "prompt.md"
    answer_file = workdir / "answer.json"
    mapping = {
        "prompt_file": str(prompt_file),
        "answer_file": str(answer_file),
        "workdir": str(workdir),
    }
    command = template.format(**mapping)
    started = time.time()
    result = subprocess.run(
        command,
        cwd=workdir,
        shell=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=1800,
        check=False,
    )
    (workdir / "agent.stdout").write_bytes(result.stdout)
    (workdir / "agent.stderr").write_bytes(result.stderr)
    return {
        "runner": "shell",
        "command_sha256": hashlib.sha256(template.encode()).hexdigest(),
        "exit_status": result.returncode,
        "answer_written": answer_file.is_file(),
        "elapsed_seconds": time.time() - started,
        "metrics": {},
    }


def find_devin_binary(explicit=None):
    candidates = []
    if explicit:
        candidates.append(Path(explicit))
    which = shutil.which("devin")
    if which:
        candidates.append(Path(which))
    candidates.append(Path("/Applications/Devin.app/Contents/Resources/app/extensions/windsurf/devin/bin/devin"))
    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate.resolve()
    raise BenchmarkError("Devin CLI binary not found; pass --devin-bin or install devin on PATH")


def run_plain_command(command, cwd=None, timeout=30):
    return subprocess.run([str(part) for part in command], cwd=cwd, text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, check=False)


def devin_preflight(devin, model):
    status = run_plain_command([devin, "auth", "status"], timeout=30)
    combined = status.stdout + status.stderr
    if status.returncode != 0 or "Not logged in" in combined:
        raise BenchmarkError("Devin CLI is not authenticated; run `devin auth login` as the user before benchmarking")
    models = run_plain_command([devin, "models", "list", "--format", "json"], timeout=60)
    if models.returncode != 0:
        raise BenchmarkError(f"could not list Devin models: {models.stderr.strip()}")
    if model not in models.stdout:
        raise BenchmarkError(f"requested exact Devin model {model!r} was not found in `devin models list`; inspect available model UIDs and update benchmark.json before running")


def write_devin_config(path, workspace, output_root):
    config = {
        "subagents_enabled": False,
        "read_config_from": {key: False for key in ["agents_standard", "cursor", "windsurf", "claude", "copilot", "codex", "kiro", "opencode", "zed", "cloud"]},
        "sandbox": {
            "allowed_domains": ["invalid.invalid"],
            "network_mode": "limited",
        },
        "permissions": {
            "deny": [
                f"Read({ROOT}/**)",
                f"Read({Path(output_root).resolve()}/**)",
                "Read(~/.ssh/**)",
                "Read(~/.aws/**)",
                "Read(~/.config/devin/**)",
                "Read(~/.local/share/devin/**)",
                "webfetch",
                "web_search",
                "Fetch(http://*)",
                "Fetch(https://*)",
            ],
            "allow": [
                f"Read({workspace.resolve()}/**)",
                f"Write({workspace.resolve()}/**)",
            ],
        },
    }
    path.write_text(json.dumps(config, indent=2), encoding="utf-8")


def metric_number(mapping, names):
    if not isinstance(mapping, dict):
        return None
    for name in names:
        value = mapping.get(name)
        if isinstance(value, (int, float)) and not isinstance(value, bool):
            return value
    return None


def extract_atif_metrics(path, denied_roots=None):
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        return {"atif_parse_error": str(exc)}
    metrics = {"atif_schema_version": data.get("schema_version"), "atif_sha256": sha256_file(path)}
    final = data.get("final_metrics") if isinstance(data, dict) else None
    if not isinstance(final, dict):
        final = data.get("metrics") if isinstance(data, dict) and isinstance(data.get("metrics"), dict) else {}
    input_tokens = metric_number(final, ["total_prompt_tokens", "prompt_tokens", "input_tokens"])
    output_tokens = metric_number(final, ["total_completion_tokens", "completion_tokens", "output_tokens"])
    cached_tokens = metric_number(final, ["total_cached_tokens", "cached_tokens", "cache_read_input_tokens"])
    cost = metric_number(final, ["total_cost_usd", "cost_usd", "cost"])
    total_steps = metric_number(final, ["total_steps", "steps"])
    if input_tokens is None or output_tokens is None:
        prompt_sum = completion_sum = cached_sum = 0
        cost_sum = 0.0
        saw_step_metrics = False
        for step in data.get("steps", []) if isinstance(data, dict) else []:
            step_metrics = step.get("metrics") if isinstance(step, dict) else None
            if not isinstance(step_metrics, dict):
                continue
            prompt = metric_number(step_metrics, ["prompt_tokens", "input_tokens"])
            completion = metric_number(step_metrics, ["completion_tokens", "output_tokens"])
            cached = metric_number(step_metrics, ["cached_tokens", "cache_read_input_tokens"])
            step_cost = metric_number(step_metrics, ["cost_usd", "cost"])
            if prompt is not None or completion is not None:
                saw_step_metrics = True
            prompt_sum += prompt or 0
            completion_sum += completion or 0
            cached_sum += cached or 0
            cost_sum += step_cost or 0
        if saw_step_metrics:
            input_tokens = prompt_sum if input_tokens is None else input_tokens
            output_tokens = completion_sum if output_tokens is None else output_tokens
            cached_tokens = cached_sum if cached_tokens is None else cached_tokens
            cost = cost_sum if cost is None else cost
    if input_tokens is not None:
        metrics["input_tokens"] = input_tokens
    if output_tokens is not None:
        metrics["output_tokens"] = output_tokens
    if cached_tokens is not None:
        metrics["cached_tokens"] = cached_tokens
    if cost is not None:
        metrics["cost_usd"] = cost
    if total_steps is not None:
        metrics["total_steps"] = total_steps
    else:
        step_count = len(data.get("steps", [])) if isinstance(data, dict) and isinstance(data.get("steps"), list) else 0
        if step_count:
            metrics["total_steps"] = step_count
    model_names = set()
    agent = data.get("agent") if isinstance(data, dict) else None
    if isinstance(agent, dict) and isinstance(agent.get("model_name"), str):
        model_names.add(agent["model_name"])
    for step in data.get("steps", []) if isinstance(data, dict) else []:
        if isinstance(step, dict) and isinstance(step.get("model_name"), str):
            model_names.add(step["model_name"])
    if model_names:
        metrics["served_model_names"] = sorted(model_names)
    tool_calls = collections.Counter()
    files_read = set()
    artifact_opened = False
    legible_used = False
    web_tool_calls = 0
    network_command_calls = 0
    denied_root_references = 0
    parent_traversal_references = 0
    denied_roots = [str(Path(root).resolve()) for root in (denied_roots or [])]
    for step in data.get("steps", []) if isinstance(data, dict) else []:
        if not isinstance(step, dict):
            continue
        for call in step.get("tool_calls", []) or []:
            if not isinstance(call, dict):
                continue
            function_name = str(call.get("function_name", ""))
            arguments = call.get("arguments") if isinstance(call.get("arguments"), dict) else {}
            argument_text = json.dumps(arguments, sort_keys=True)
            tool_calls[function_name] += 1
            for key in ("path", "file_path", "filename"):
                value = arguments.get(key)
                if isinstance(value, str):
                    files_read.add(value)
            if "legible/" in argument_text or ".legible" in argument_text:
                artifact_opened = True
            if "tools/legible" in argument_text or "./tools/legible" in argument_text:
                legible_used = True
            if function_name in {"webfetch", "web_search"}:
                web_tool_calls += 1
            command_text = str(arguments.get("command", ""))
            if function_name == "exec" and any(token in command_text for token in ("curl ", "curl	", "wget ", "wget	", "https://", "http://")):
                network_command_calls += 1
            if any(root and root in argument_text for root in denied_roots):
                denied_root_references += 1
            if "../" in argument_text:
                parent_traversal_references += 1
    if tool_calls:
        metrics["tool_calls"] = dict(tool_calls)
    if files_read:
        metrics["files_read"] = sorted(files_read)
    metrics["artifact_opened"] = artifact_opened
    metrics["legible_used"] = legible_used
    metrics["security_audit"] = {
        "web_tool_calls": web_tool_calls,
        "network_command_calls": network_command_calls,
        "denied_root_references": denied_root_references,
        "parent_traversal_references": parent_traversal_references,
    }
    if final:
        metrics["final_metrics"] = final
    return metrics


def copy_run_outputs(stage_workspace, workdir, export_path):
    source = stage_workspace / "answer.json"
    if source.is_file():
        shutil.copy2(source, workdir / "answer.json")
    if export_path.is_file():
        shutil.copy2(export_path, workdir / "transcript.atif.json")


def run_devin(config, workdir, output_root, devin_bin=None, model=None):
    devin = find_devin_binary(devin_bin)
    devin_settings = config.get("devin_model_settings", {})
    model = model or devin_settings.get("model", "swe-2-1-medium")
    version_result = run_plain_command([devin, "version"], timeout=15)
    devin_version = (version_result.stdout or version_result.stderr).strip()
    timeout_seconds = int(devin_settings.get("max_seconds_per_run", 1200))
    started = time.time()
    staging_parent = Path(tempfile.mkdtemp(prefix="legible-devin-bench-"))
    stage_workspace = staging_parent / "workspace"
    export_path = staging_parent / "transcript.atif.json"
    config_path = staging_parent / "devin-config.json"
    try:
        shutil.copytree(
            workdir,
            stage_workspace,
            ignore=shutil.ignore_patterns("answer.json", "score.json", "run_result.json", "transcript.json", "transcript.atif.json", "agent.stdout", "agent.stderr"),
        )
        write_devin_config(config_path, stage_workspace, output_root)
        command = [
            str(devin), "--sandbox", "--permission-mode", "autonomous", "--process-model", "in-process",
            "--model", model, "--config", str(config_path), "--print", "--prompt-file", str(stage_workspace / "prompt.md"),
            "--export", str(export_path), "--respect-workspace-trust", "false",
        ]
        result = subprocess.run(command, cwd=stage_workspace, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout_seconds, check=False)
        (workdir / "agent.stdout").write_bytes(result.stdout)
        (workdir / "agent.stderr").write_bytes(result.stderr)
        copy_run_outputs(stage_workspace, workdir, export_path)
        metrics = extract_atif_metrics(workdir / "transcript.atif.json", [ROOT, Path(output_root).resolve()])
        if result.returncode != 0:
            stderr_tail = result.stderr.decode("utf-8", "replace")[-1000:]
            raise BenchmarkError(f"Devin CLI exited with status {result.returncode}: {stderr_tail}")
        return {
            "runner": "devin",
            "requested_model": model,
            "devin_version": devin_version,
            "command_sha256": hashlib.sha256(("devin:" + model + ":sandbox:autonomous:in-process").encode()).hexdigest(),
            "exit_status": result.returncode,
            "answer_written": (workdir / "answer.json").is_file(),
            "elapsed_seconds": time.time() - started,
            "metrics": metrics,
        }
    finally:
        shutil.rmtree(staging_parent, ignore_errors=True)


def iter_run_dirs(out):
    rows = []
    for meta_path in Path(out).rglob("run_meta.json"):
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        rows.append((meta.get("replicate", 0), meta.get("program", ""), meta.get("condition", ""), meta_path.parent))
    for _replicate, _program, _condition, workdir in sorted(rows):
        yield workdir


def load_run_meta(workdir):
    return json.loads((workdir / "run_meta.json").read_text(encoding="utf-8"))


def run_runs(args):
    config = load_config(args.config)
    if args.runner == "shell" and args.agent_command == "{prompt_file}":
        raise BenchmarkError("--runner shell requires --agent-command")
    if args.runner == "devin":
        devin = find_devin_binary(args.devin_bin)
        devin_model = args.devin_model or config.get("devin_model_settings", {}).get("model", "swe-2-1-medium")
        devin_preflight(devin, devin_model)
    out = Path(args.out)
    for workdir in iter_run_dirs(out):
        meta = load_run_meta(workdir)
        if args.condition and meta["condition"] not in args.condition:
            continue
        if args.program and meta["program"] not in args.program:
            continue
        if args.replicate and meta["replicate"] not in args.replicate:
            continue
        result_path = workdir / "run_result.json"
        previous = None
        if result_path.exists():
            try:
                previous = json.loads(result_path.read_text(encoding="utf-8"))
            except json.JSONDecodeError:
                previous = None
            if not args.overwrite and previous and not previous.get("error"):
                continue
        answer_path = workdir / "answer.json"
        if answer_path.exists():
            answer_path.unlink()
        try:
            if args.runner == "anthropic":
                result = run_anthropic(config, workdir, meta["program"], meta["condition"], args.api_key_file)
            elif args.runner == "devin":
                result = run_devin(config, workdir, out, args.devin_bin, args.devin_model)
            else:
                result = run_shell_command(workdir, args.agent_command)
            result["error"] = None
        except Exception as exc:
            result = {"runner": args.runner, "error": str(exc), "answer_written": False}
        result["attempt"] = (previous or {}).get("attempt", 0) + 1
        result_path.write_text(json.dumps(result, indent=2), encoding="utf-8")
        grade_one(config, workdir)
        print(f"{workdir}: answer_written={result.get('answer_written')} error={result.get('error')}")


def canonical_value(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def get_path(obj, path):
    current = obj
    for part in path.split("."):
        if not isinstance(current, dict) or part not in current:
            return False, None
        current = current[part]
    return True, current


def score_weighted_set(actual, expected, points):
    if not isinstance(actual, list) or not expected:
        return 0.0, {"correct": 0, "extra": len(actual) if isinstance(actual, list) else 0, "missing": len(expected)}
    expected_counts = collections.Counter(canonical_value(value) for value in expected)
    actual_counts = collections.Counter(canonical_value(value) for value in actual)
    correct = sum(min(count, expected_counts[key]) for key, count in actual_counts.items() if key in expected_counts)
    extra = sum(max(0, count - expected_counts.get(key, 0)) for key, count in actual_counts.items())
    total = len(expected)
    score = points * correct / total - points * extra / total
    score = max(0.0, min(float(points), score))
    return score, {"correct": correct, "extra": extra, "missing": total - correct}


def score_check(task_answer, check):
    found, actual = get_path(task_answer, check["path"])
    if check["op"] == "eq":
        ok = found and type(actual) is type(check["value"]) and actual == check["value"]
        return (float(check["points"]) if ok else 0.0), {
            "op": "eq",
            "path": check["path"],
            "ok": ok,
            "found": found,
            "actual": actual,
        }
    if check["op"] == "weighted_set":
        actual_value = actual if found else []
        score, detail = score_weighted_set(actual_value, check["expected"], check["points"])
        detail.update({"op": "weighted_set", "path": check["path"], "found": found})
        return score, detail
    raise BenchmarkError(f"unknown check op {check['op']}")


def grade_answers(config, program, answers):
    tasks = [task for task in config["tasks"] if task["program"] == program]
    possible = sum(task["points"] for task in tasks)
    earned = 0.0
    task_results = {}
    for task in tasks:
        task_answer = answers.get(task["id"], {}) if isinstance(answers, dict) else {}
        if not isinstance(task_answer, dict):
            task_answer = {}
        task_score = 0.0
        checks = []
        for check in task["checks"]:
            score, detail = score_check(task_answer, check)
            task_score += score
            checks.append(detail)
        task_score = max(0.0, min(float(task["points"]), task_score))
        earned += task_score
        task_results[task["id"]] = {
            "score": task_score,
            "possible": task["points"],
            "checks": checks,
        }
    return {
        "earned": earned,
        "possible": possible,
        "normalized": earned / possible if possible else 0.0,
        "tasks": task_results,
    }


def grade_one(config, workdir):
    meta = load_run_meta(workdir)
    answer_path = workdir / "answer.json"
    parse_error = None
    answers = {}
    if answer_path.is_file():
        try:
            answers = json.loads(answer_path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as exc:
            parse_error = str(exc)
    else:
        parse_error = "answer.json missing"
    score = grade_answers(config, meta["program"], answers)
    score["parse_error"] = parse_error
    (workdir / "score.json").write_text(json.dumps(score, indent=2), encoding="utf-8")
    return score


def grade_all(args):
    config = load_config(args.config)
    count = 0
    for workdir in iter_run_dirs(args.out):
        grade_one(config, workdir)
        count += 1
    print(f"graded {count} runs")


def mean(values):
    return sum(values) / len(values) if values else None


def sanitize_files_read(paths):
    sanitized = []
    for path in paths or []:
        marker = "/workspace/"
        if marker in path:
            path = path.split(marker, 1)[1]
        sanitized.append(path)
    return sanitized


def aggregate(values):
    numbers = [value for value in values if value is not None]
    if not numbers:
        return {"n": 0}
    return {
        "n": len(numbers),
        "mean": mean(numbers),
        "median": statistics.median(numbers),
        "min": min(numbers),
        "max": max(numbers),
        "stdev": statistics.stdev(numbers) if len(numbers) > 1 else 0.0,
        "distribution": numbers,
    }


def report(args):
    config = load_config(args.config)
    out = Path(args.out)
    rows = []
    for workdir in iter_run_dirs(out):
        meta = load_run_meta(workdir)
        score_path = workdir / "score.json"
        if not score_path.is_file():
            continue
        score = json.loads(score_path.read_text(encoding="utf-8"))
        result_path = workdir / "run_result.json"
        result = json.loads(result_path.read_text(encoding="utf-8")) if result_path.is_file() else {}
        metrics = result.get("metrics") or {}
        infrastructure_error = result.get("error")
        rows.append({
            "program": meta["program"],
            "condition": meta["condition"],
            "replicate": meta["replicate"],
            "earned": score["earned"],
            "possible": score["possible"],
            "normalized": score["normalized"],
            "parse_error": score.get("parse_error"),
            "infrastructure_error": infrastructure_error,
            "input_tokens": metrics.get("input_tokens"),
            "output_tokens": metrics.get("output_tokens"),
            "cached_tokens": metrics.get("cached_tokens"),
            "noncached_input_tokens": (metrics.get("input_tokens") - metrics.get("cached_tokens")) if metrics.get("input_tokens") is not None and metrics.get("cached_tokens") is not None else None,
            "total_steps": metrics.get("total_steps"),
            "elapsed_seconds": result.get("elapsed_seconds"),
            "tool_result_bytes": metrics.get("tool_result_bytes"),
            "artifact_opened": metrics.get("artifact_opened"),
            "legible_used": metrics.get("legible_used"),
            "files_read": sanitize_files_read(metrics.get("files_read", [])),
            "atif_sha256": metrics.get("atif_sha256"),
            "attempt": result.get("attempt"),
            "answer_written": result.get("answer_written"),
            "requested_model": result.get("requested_model") or result.get("model"),
            "served_model_names": metrics.get("served_model_names"),
            "devin_version": result.get("devin_version"),
            "exit_status": result.get("exit_status"),
            "security_audit": metrics.get("security_audit"),
        })

    grouped = collections.defaultdict(list)
    for row in rows:
        if not row.get("infrastructure_error"):
            grouped[(row["program"], row["condition"])].append(row)

    program_groups = {}
    for (program, condition), group_rows in sorted(grouped.items()):
        program_groups[f"{program}/{condition}"] = {
            "accuracy": aggregate([row["normalized"] for row in group_rows]),
            "input_tokens": aggregate([row["input_tokens"] for row in group_rows]),
            "noncached_input_tokens": aggregate([row["noncached_input_tokens"] for row in group_rows]),
            "cached_tokens": aggregate([row["cached_tokens"] for row in group_rows]),
            "output_tokens": aggregate([row["output_tokens"] for row in group_rows]),
            "total_steps": aggregate([row["total_steps"] for row in group_rows]),
            "elapsed_seconds": aggregate([row["elapsed_seconds"] for row in group_rows]),
            "tool_result_bytes": aggregate([row["tool_result_bytes"] for row in group_rows]),
        }

    by_condition = collections.defaultdict(lambda: collections.defaultdict(list))
    for row in rows:
        if not row.get("infrastructure_error"):
            by_condition[row["condition"]][row["program"]].append(row)
    overall = {}
    for condition, programs in sorted(by_condition.items()):
        program_means = []
        input_program_means = []
        for program_rows in programs.values():
            values = [row["normalized"] for row in program_rows]
            inputs = [row["input_tokens"] for row in program_rows if row["input_tokens"] is not None]
            if values:
                program_means.append(mean(values))
            if inputs:
                input_program_means.append(mean(inputs))
        overall[condition] = {
            "accuracy_mean_across_programs": mean(program_means),
            "input_tokens_mean_across_programs": mean(input_program_means),
            "program_means": program_means,
            "input_token_program_means": input_program_means,
        }

    def close_enough(value):
        return round(value or 0.0, 9)

    raw_acc = overall.get("raw", {}).get("accuracy_mean_across_programs")
    select_acc = overall.get("select", {}).get("accuracy_mean_across_programs")
    full_acc = overall.get("full", {}).get("accuracy_mean_across_programs")
    raw_cost = overall.get("raw", {}).get("input_tokens_mean_across_programs")
    select_cost = overall.get("select", {}).get("input_tokens_mean_across_programs")
    full_cost = overall.get("full", {}).get("input_tokens_mean_across_programs")
    decision = {"evaluable": False}
    if None not in {raw_acc, select_acc, full_acc, raw_cost, select_cost, full_cost}:
        thresholds = config.get("design", {}).get("decision_thresholds", {})
        required_accuracy_gain = thresholds.get("accuracy_gain_select_minus_raw", 0.10)
        max_select_raw_cost_ratio = thresholds.get("cost_ratio_select_over_raw_max", 0.70)
        compare_select_to_full = thresholds.get("compare_select_to_full", True)
        max_select_full_cost_ratio = thresholds.get("cost_ratio_select_over_full_max", 0.50)
        allowed_full_accuracy_deficit = thresholds.get("accuracy_deficit_select_minus_full_allowed", -0.05)
        accuracy_gain = close_enough(select_acc - raw_acc)
        select_raw_ratio = close_enough(select_cost / raw_cost) if raw_cost else None
        accuracy_delta_full = close_enough(select_acc - full_acc)
        select_full_ratio = close_enough(select_cost / full_cost) if full_cost else None
        decision = {
            "evaluable": True,
            "accuracy_gain_select_minus_raw": accuracy_gain,
            "cost_ratio_select_over_raw": select_raw_ratio,
            "accuracy_delta_select_minus_full": accuracy_delta_full,
            "cost_ratio_select_over_full": select_full_ratio,
            "strong_select_support": accuracy_gain >= required_accuracy_gain and raw_cost > 0 and select_raw_ratio is not None and select_raw_ratio <= max_select_raw_cost_ratio,
            "select_preferred_to_full": (
                accuracy_delta_full >= allowed_full_accuracy_deficit and full_cost > 0 and select_full_ratio is not None and select_full_ratio <= max_select_full_cost_ratio
            ) if compare_select_to_full else None,
            "thresholds": {
                "accuracy_gain_select_minus_raw": required_accuracy_gain,
                "cost_ratio_select_over_raw_max": max_select_raw_cost_ratio,
                "compare_select_to_full": compare_select_to_full,
                "cost_ratio_select_over_full_max": max_select_full_cost_ratio if compare_select_to_full else None,
                "accuracy_deficit_select_minus_full_allowed": allowed_full_accuracy_deficit if compare_select_to_full else None,
            },
        }

    summary = {
        "rows": rows,
        "program_groups": program_groups,
        "overall": overall,
        "decision": decision,
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    with open(out / "summary.csv", "w", encoding="utf-8") as handle:
        handle.write("program,condition,replicate,earned,possible,normalized,input_tokens,cached_tokens,noncached_input_tokens,output_tokens,total_steps,elapsed_seconds,tool_result_bytes,artifact_opened,legible_used,infrastructure_error,parse_error\n")
        for row in rows:
            handle.write(
                f"{row['program']},{row['condition']},{row['replicate']},{row['earned']},{row['possible']},{row['normalized']},"
                f"{row['input_tokens']},{row['cached_tokens']},{row['noncached_input_tokens']},{row['output_tokens']},{row['total_steps']},{row['elapsed_seconds']},{row['tool_result_bytes']},{row['artifact_opened']},{row['legible_used']},{json.dumps(row['infrastructure_error'])},{json.dumps(row['parse_error'])}\n"
            )
    print(json.dumps({"overall": overall, "decision": decision}, indent=2))


def build_parser():
    parser = argparse.ArgumentParser(description="Run the preregistered raw-vs-Legible benchmark")
    parser.add_argument("--config", default=str(DEFAULT_CONFIG))
    sub = parser.add_subparsers(dest="command", required=True)

    prepare_parser = sub.add_parser("prepare")
    prepare_parser.add_argument("--out", required=True)
    prepare_parser.add_argument("--corpus", default=str(ROOT / "corpora" / "orca"))
    prepare_parser.add_argument("--legible", default=str(ROOT / "target" / "release" / "legible"))
    prepare_parser.add_argument("--force", action="store_true")
    prepare_parser.set_defaults(func=prepare)

    run_parser = sub.add_parser("run")
    run_parser.add_argument("--out", required=True)
    run_parser.add_argument("--runner", choices=["anthropic", "devin", "shell"], default="devin")
    run_parser.add_argument("--agent-command", default="{prompt_file}")
    run_parser.add_argument("--devin-bin")
    run_parser.add_argument("--devin-model")
    run_parser.add_argument("--api-key-file")
    run_parser.add_argument("--condition", action="append")
    run_parser.add_argument("--program", action="append")
    run_parser.add_argument("--replicate", type=int, action="append")
    run_parser.add_argument("--overwrite", action="store_true")
    run_parser.set_defaults(func=run_runs)

    grade_parser = sub.add_parser("grade")
    grade_parser.add_argument("--out", required=True)
    grade_parser.set_defaults(func=grade_all)

    report_parser = sub.add_parser("report")
    report_parser.add_argument("--out", required=True)
    report_parser.set_defaults(func=report)
    return parser


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        args.func(args)
    except BenchmarkError as exc:
        print(f"benchmark error: {exc}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
