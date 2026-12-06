#!/usr/bin/env python3
"""Head-to-head COBOL->Java translation benchmark on unseen mainframe repos.

Compares:
  - raw:     COBOL source + copybooks + CobolRuntime.java + ProgramContract.java (no Codec/Stage0/EquivalenceHarness/manifest/legible)
  - legible: COBOL source + copybooks + full `legible translate` workspace + `tools/legible` (`verify-java --standalone-candidate`)

Evaluates every run on 2,000 held-out fuzz inputs (--seed 99999) against Stage0Program,
measuring compilation, anti-cheat standalone compliance, held-out behavioral pass rate
(matched / 2000), 100%-equivalence rate, tokens, steps, and wall-clock time.
"""

import argparse
import collections
import csv
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time

spec = importlib.util.spec_from_file_location("run_benchmark", Path(__file__).with_name("run_benchmark.py"))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

ROOT = Path(__file__).resolve().parents[1]
JAVAC = "/opt/homebrew/opt/openjdk/bin/javac" if Path("/opt/homebrew/opt/openjdk/bin/javac").exists() else "javac"
JAVA = "/opt/homebrew/opt/openjdk/bin/java" if Path("/opt/homebrew/opt/openjdk/bin/java").exists() else "java"
HELDOUT_SEED = 99999
HELDOUT_RUNS = 2000

UNSEEN_PROGRAMS = {
    "CSUTLDTC": {
        "source": ROOT / "corpora/carddemo/app/cbl/CSUTLDTC.cbl",
        "copy_paths": [
            ROOT / "corpora/carddemo/app/cpy",
            ROOT / "corpora/carddemo/app/cpy-bms",
        ],
        "suite": "AWS CardDemo",
        "description": "IBM LE date-validation subprogram with OCCURS DEPENDING ON VSTRING, binary S9(4)/S9(9), REDEFINES, hex 88-level feedback codes, and CALL 'CEEDAYS'",
    },
    "CBACT01C": {
        "source": ROOT / "corpora/carddemo/app/cbl/CBACT01C.cbl",
        "copy_paths": [
            ROOT / "corpora/carddemo/app/cpy",
            ROOT / "corpora/carddemo/app/cpy-bms",
        ],
        "suite": "AWS CardDemo",
        "description": "VSAM/sequential batch account processor with 4 files, FILE STATUS, COMP-3 packed decimals, REDEFINES, OCCURS 5 array population, and CALL 'COBDATFT'/'CEE3ABD'",
    },
    "CBEXPORT": {
        "source": ROOT / "corpora/carddemo/app/cbl/CBEXPORT.cbl",
        "copy_paths": [
            ROOT / "corpora/carddemo/app/cpy",
            ROOT / "corpora/carddemo/app/cpy-bms",
        ],
        "suite": "AWS CardDemo",
        "description": "Multi-record customer/account/card/xref/transaction export processor with 7 COMP-3 fields, 6 REDEFINES record variants, 6 files, and FUNCTION CURRENT-DATE",
    },
}

CANDIDATE_STUB = """import java.math.BigDecimal;

public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    // Implement clean, standalone, idiomatic Java equivalent to the COBOL program.
    throw new UnsupportedOperationException("CandidateProgram not yet implemented");
  }
}
"""

HELDOUT_GRADER_JAVA = """import java.util.Map;

public final class HeldoutGrader {
  public static void main(String[] args) {
    int runs = Integer.parseInt(args[0]);
    long seed = Long.parseLong(args[1]);
    int passed = 0;
    String firstDiff = "";
    int firstFailRun = -1;
    for (int run = 0; run < runs; run++) {
      long runSeed = HostEnv.mix(seed + run * 0x9e3779b97f4a7c15L);
      ProgramContext stageCtx = EquivalenceHarness.makeContextForGrader(runSeed);
      ProgramContext candCtx = EquivalenceHarness.copyInputContextForGrader(stageCtx);
      String stageErr = "";
      String candErr = "";
      try { new Stage0Program().execute(stageCtx); }
      catch (Throwable t) { stageErr = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
      try { new CandidateProgram().execute(candCtx); }
      catch (Throwable t) { candErr = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
      String diff = EquivalenceHarness.compareContextsForGrader(stageCtx, candCtx, stageErr, candErr);
      if (diff == null) {
        passed++;
      } else if (firstFailRun < 0) {
        firstFailRun = run;
        firstDiff = diff.replace('\\n', ' ');
      }
    }
    System.out.println("HELDOUT_RESULT passed=" + passed + " total=" + runs + " first_fail_run=" + firstFailRun);
    if (!firstDiff.isEmpty()) {
      System.out.println("HELDOUT_FIRST_DIFF " + firstDiff);
    }
  }
}
"""


def strip_codec_from_contract(contract_text):
    marker = "/** Typed boundary codec"
    idx = contract_text.find(marker)
    if idx < 0:
        idx = contract_text.find("final class Codec")
    return contract_text[:idx].rstrip() + "\n" if idx >= 0 else contract_text


def expose_grader_hooks(harness_text):
    text = re.sub(
        r"private static ProgramContext makeContext\(",
        "static ProgramContext makeContextForGrader(long seed) { return makeContext(seed, true); }\n  private static ProgramContext makeContext(",
        harness_text,
        count=1,
    )
    text = re.sub(
        r"private static ProgramContext copyInputContext\(",
        "static ProgramContext copyInputContextForGrader(ProgramContext src) { return copyInputContext(src); }\n  private static ProgramContext copyInputContext(",
        text,
        count=1,
    )
    text = re.sub(
        r"private static String compareContexts\(",
        "static String compareContextsForGrader(ProgramContext a, ProgramContext b, String ae, String be) { return compareContexts(a, b, ae, be); }\n  private static String compareContexts(",
        text,
        count=1,
    )
    return text


def strip_java_comments_and_strings(source):
    pattern = re.compile(r'//.*?$|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'', re.S | re.M)
    return pattern.sub(" ", source)


def check_standalone_clean(candidate_text):
    cleaned = strip_java_comments_and_strings(candidate_text)
    forbidden = [
        ("Stage0Program", "references Stage0Program"),
        ("PerformFrame", "copies Stage0 PerformFrame state machine"),
        ("ExecState", "copies Stage0 ExecState"),
        ("runRange(", "copies Stage0 runRange dispatcher"),
        ("st.mem(", "copies Stage0 st.mem raw key dispatcher"),
    ]
    for token, reason in forbidden:
        if token in cleaned:
            return False, reason
    return True, None


def build_prompt(program, condition, manifest):
    linkage_names = [f"{p['ordinal']}: {p['name']} ({p['byte_length']} bytes)" for p in manifest.get("linkage_params", [])]
    file_specs = [f"{f['select']} (record {f.get('record_length', '?')} bytes, status={f.get('file_status') or 'none'})" for f in manifest.get("files", [])]
    common_rules = f"""Target file to edit: `CandidateProgram.java` (implementing `ProgramContract.execute(ProgramContext ctx)`).

Runtime & HostEnv contract (defined in `ProgramContract.java` and `CobolRuntime.java`, which you must NOT modify):
- Linkage parameters (`PROCEDURE DIVISION USING`): {', '.join(linkage_names) if linkage_names else 'none'} — access via `ctx.arg(index, "<NAME>", byteLen)`.
- Return code (`RETURN-CODE`): assign `ctx.returnCode` (int).
- Files (`SELECT` names): {', '.join(file_specs) if file_specs else 'none'}.
  - `ctx.env.openFile("<SELECT-NAME>", "<INPUT|OUTPUT|I-O|EXTEND>")`
  - `boolean eof = ctx.env.readFile("<SELECT-NAME>", recordBytes)` (writes into `recordBytes`; if file has `FILE STATUS`, status is `"10"` on EOF else `"00"`; `OPEN`/`CLOSE` set status `"00"`)
  - `boolean invalidKey = ctx.env.writeFile("<SELECT-NAME>", recordBytes)` / `rewriteFile` / `deleteFile` (if `FILE STATUS` exists, `"23"` when `invalidKey` is true else `"00"`)
  - `ctx.env.closeFile("<SELECT-NAME>")`
- External calls: `ctx.env.call("<TARGET>", argByteArrays...)` (mutates passed `byte[]` args in place; copy back into caller fields).
- Display: `ctx.env.display(text)`
- Current date (`FUNCTION CURRENT-DATE`): `ctx.env.currentDate()` (21-char COBOL timestamp string; NEVER use system wall-clock time).
- OpenJDK `javac` and `java` are at `/opt/homebrew/opt/openjdk/bin/` (pass `-J-XX:-UsePerfData` to `javac` and `-XX:-UsePerfData` to `java`).
- Web and network tools (`web_search`, `webfetch`, `curl`) are disabled in this sandbox; do NOT call them.

Strict requirements:
- Write clean, structured, human-readable Java methods and local state in `CandidateProgram.java`.
- Do NOT reference `Stage0Program` and do NOT copy/emit a `switch (pc)` / `PerformFrame` / `ExecState` / `runRange(` / `st.mem(` paragraph state machine.
- Do NOT modify `CobolRuntime.java` or `ProgramContract.java` (grading uses fresh copies of all other files and tests ONLY your `CandidateProgram.java` across 2,000 held-out valid inputs!)."""

    if condition == "raw":
        materials = (
            f"Available materials: raw COBOL source at `src/{program}.cbl`, resolved copybooks under `copybooks/`, "
            "`CobolRuntime.java`, `ProgramContract.java`, and starter `CandidateProgram.java`. "
            "No Legible binary, manifest, or Stage-0 translation is available in this condition."
        )
    elif condition == "legible":
        materials = (
            f"Available materials: raw COBOL source at `src/{program}.cbl`, resolved copybooks under `copybooks/`, "
            "`CobolRuntime.java`, `ProgramContract.java` (including typed `Codec` helpers), `manifest.json` (exact byte offsets, PICs, COMP-3/REDEFINES layouts), "
            "`Stage0Program.java` (deterministic mechanical reference), `EquivalenceHarness.java`, and `tools/legible`.\n"
            "Workflow: inspect `manifest.json` and `Stage0Program.java` to understand exact byte offsets and edge-case semantics without guessing, "
            "write clean structured idiomatic Java in `CandidateProgram.java`, and run:\n"
            "  `tools/legible verify-java --dir . --runs 500 --seed 1 --valid-only --standalone-candidate`\n"
            "until it passes with `status=ok` and 0 mismatches!"
        )
    elif condition == "blackbox":
        materials = (
            f"Available materials: raw COBOL source at `src/{program}.cbl`, resolved copybooks under `copybooks/`, "
            "`CobolRuntime.java`, `ProgramContract.java`, compact byte-offset summary `layout.txt`, precompiled `oracle.jar`, and `tools/legible`.\n"
            "Workflow: read `src/{program}.cbl` and `layout.txt` (exact byte offsets, lengths, PICs, COMP-3/REDEFINES), "
            "write clean structured idiomatic Java directly in `CandidateProgram.java`, and run the black-box verifier:\n"
            "  `tools/legible verify-java --dir . --runs 500 --seed 1 --valid-only --standalone-candidate`\n"
            "until it passes with `status=ok`! Note: `tools/legible` in this environment ONLY supports `verify-java` — "
            "translation/reference generation is not available, so do not attempt it. Do NOT inspect, decompile, or "
            "disassemble `oracle.jar` — rely on the COBOL source, `layout.txt`, and `verify-java`'s counterexamples."
        )
    else:
        raise ValueError(condition)

    return f"""You are translating an unseen legacy mainframe COBOL program (`{program}`) into clean, behaviorally equivalent Java.

{materials}

{common_rules}
"""


def resolved_copybooks(legible_bin, source, copy_paths):
    cmd = [str(legible_bin), str(source), "--select", "copies", "--format", "jsonl"]
    for cp in copy_paths:
        cmd.extend(["--copy-path", str(cp)])
    proc = subprocess.run(cmd, capture_output=True, text=True, check=True)
    files = {}
    out = []
    for line in proc.stdout.splitlines():
        rec = json.loads(line)
        if rec.get("type") == "file":
            files[rec["id"]] = rec["path"]
        elif rec.get("type") == "copy" and rec.get("path_file"):
            p = Path(files[rec["path_file"]])
            if p.is_file() and p not in out:
                out.append(p)
    return out


def prepare(args):
    out = Path(args.out).resolve()
    legible = Path(args.legible).resolve()
    if out.exists():
        if not args.force:
            raise SystemExit(f"{out} exists; pass --force")
        shutil.rmtree(out)
    out.mkdir(parents=True)
    (out / ".legible-translate-bench").write_text("translate bench\n", encoding="utf-8")

    for program, spec_info in UNSEEN_PROGRAMS.items():
        ref_dir = out / "_reference" / program
        ref_dir.mkdir(parents=True)
        cmd = [str(legible), "translate", str(spec_info["source"]), "--to", "java", "--out-dir", str(ref_dir)]
        for cp in spec_info["copy_paths"]:
            cmd.extend(["--copy-path", str(cp)])
        subprocess.run(cmd, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        bb_dir = out / "_reference_bb" / program
        bb_dir.mkdir(parents=True)
        bb_cmd = cmd[:cmd.index("--out-dir") + 1] + [str(bb_dir), "--black-box"] + cmd[cmd.index("--out-dir") + 2:]
        subprocess.run(bb_cmd, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        manifest = json.loads((ref_dir / "manifest.json").read_text(encoding="utf-8"))
        copies = resolved_copybooks(legible, spec_info["source"], spec_info["copy_paths"])

        for condition in ("raw", "legible", "blackbox"):
            for rep in range(1, args.replicates + 1):
                wdir = out / program / condition / f"rep{rep}"
                (wdir / "src").mkdir(parents=True)
                (wdir / "copybooks").mkdir(parents=True)
                shutil.copy2(spec_info["source"], wdir / "src" / f"{program}.cbl")
                for cp_file in copies:
                    shutil.copy2(cp_file, wdir / "copybooks" / cp_file.name)
                shutil.copy2(ref_dir / "CobolRuntime.java", wdir / "CobolRuntime.java")
                if condition == "raw":
                    raw_contract = strip_codec_from_contract((ref_dir / "ProgramContract.java").read_text(encoding="utf-8"))
                    (wdir / "ProgramContract.java").write_text(raw_contract, encoding="utf-8")
                elif condition == "legible":
                    shutil.copy2(ref_dir / "ProgramContract.java", wdir / "ProgramContract.java")
                    shutil.copy2(ref_dir / "Stage0Program.java", wdir / "Stage0Program.java")
                    shutil.copy2(ref_dir / "EquivalenceHarness.java", wdir / "EquivalenceHarness.java")
                    shutil.copy2(ref_dir / "manifest.json", wdir / "manifest.json")
                    (wdir / "tools").mkdir()
                    shutil.copy2(legible, wdir / "tools" / "legible")
                elif condition == "blackbox":
                    shutil.copy2(bb_dir / "ProgramContract.java", wdir / "ProgramContract.java")
                    shutil.copy2(bb_dir / "layout.txt", wdir / "layout.txt")
                    shutil.copy2(bb_dir / "oracle.jar", wdir / "oracle.jar")
                    (wdir / "tools").mkdir()
                    # Verifier-only shim: the workspace must not expose `translate`, or the
                    # agent regenerates the verbose Stage0Program reference and the black-box
                    # measurement is invalidated. The real binary is hidden under a dot name.
                    shutil.copy2(legible, wdir / "tools" / ".legible-core")
                    shim = (
                        "#!/bin/sh\n"
                        "# Black-box verifier-only interface. Translation/reference generation\n"
                        "# is not available in this environment.\n"
                        'if [ "$1" = "verify-java" ]; then shift; fi\n'
                        'exec "$(dirname "$0")/.legible-core" verify-java "$@"\n'
                    )
                    shim_path = wdir / "tools" / "legible"
                    shim_path.write_text(shim, encoding="utf-8")
                    shim_path.chmod(0o755)
                (wdir / "CandidateProgram.java").write_text(CANDIDATE_STUB, encoding="utf-8")
                prompt = build_prompt(program, condition, manifest)
                (wdir / "prompt.md").write_text(prompt, encoding="utf-8")
                meta = {
                    "program": program,
                    "condition": condition,
                    "replicate": rep,
                    "prompt_sha256": hashlib.sha256(prompt.encode()).hexdigest(),
                    "source_sha256": bench.sha256_file(wdir / "src" / f"{program}.cbl"),
                }
                (wdir / "run_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")
    print(f"prepared {len(UNSEEN_PROGRAMS) * 3 * args.replicates} runs under {out}")


def run_one_devin(workdir, output_root, devin_bin, model, timeout_seconds=1800):
    devin = bench.find_devin_binary(devin_bin)
    version_res = bench.run_plain_command([devin, "version"], timeout=15)
    devin_version = (version_res.stdout or version_res.stderr).strip()
    started = time.time()
    staging_parent = Path(tempfile.mkdtemp(prefix="legible-javabench-"))
    stage_workspace = staging_parent / "workspace"
    export_path = staging_parent / "transcript.atif.json"
    config_path = staging_parent / "devin-config.json"
    try:
        shutil.copytree(
            workdir,
            stage_workspace,
            ignore=shutil.ignore_patterns("score.json", "run_result.json", "transcript.atif.json", "agent.stdout", "agent.stderr", "classes"),
        )
        bench.write_devin_config(config_path, stage_workspace, output_root)
        env = dict(os.environ)
        env["PATH"] = f"/opt/homebrew/opt/openjdk/bin:{env.get('PATH', '')}"
        env["JAVA_TOOL_OPTIONS"] = "-XX:-UsePerfData"
        command = [
            str(devin), "--sandbox", "--permission-mode", "autonomous", "--process-model", "in-process",
            "--model", model, "--config", str(config_path), "--print",
            "--prompt-file", str(stage_workspace / "prompt.md"),
            "--export", str(export_path), "--respect-workspace-trust", "false",
        ]
        result = subprocess.run(command, cwd=stage_workspace, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout_seconds, check=False)
        (workdir / "agent.stdout").write_bytes(result.stdout)
        (workdir / "agent.stderr").write_bytes(result.stderr)
        cand = stage_workspace / "CandidateProgram.java"
        if cand.is_file():
            shutil.copy2(cand, workdir / "CandidateProgram.java")
        if export_path.is_file():
            shutil.copy2(export_path, workdir / "transcript.atif.json")
        metrics = bench.extract_atif_metrics(workdir / "transcript.atif.json", [ROOT, Path(output_root).resolve()])
        if result.returncode != 0:
            stderr_tail = result.stderr.decode("utf-8", "replace")[-800:]
            raise bench.BenchmarkError(f"Devin CLI exited with {result.returncode}: {stderr_tail}")
        return {
            "runner": "devin",
            "requested_model": model,
            "devin_version": devin_version,
            "exit_status": result.returncode,
            "elapsed_seconds": time.time() - started,
            "metrics": metrics,
            "error": None,
        }
    finally:
        shutil.rmtree(staging_parent, ignore_errors=True)


def grade_one(out_root, workdir):
    meta = bench.load_run_meta(workdir)
    ref_dir = Path(out_root) / "_reference" / meta["program"]
    cand_path = workdir / "CandidateProgram.java"
    if not cand_path.is_file():
        score = {"compiles": False, "standalone_clean": False, "passed_runs": 0, "total_runs": HELDOUT_RUNS, "pass_rate": 0.0, "exact_100pct": False, "reason": "missing CandidateProgram.java"}
        (workdir / "score.json").write_text(json.dumps(score, indent=2), encoding="utf-8")
        return score

    cand_text = cand_path.read_text(encoding="utf-8", errors="replace")
    clean_ok, clean_reason = check_standalone_clean(cand_text)
    if not clean_ok:
        score = {"compiles": False, "standalone_clean": False, "passed_runs": 0, "total_runs": HELDOUT_RUNS, "pass_rate": 0.0, "exact_100pct": False, "reason": clean_reason}
        (workdir / "score.json").write_text(json.dumps(score, indent=2), encoding="utf-8")
        return score

    gdir = Path(tempfile.mkdtemp(prefix="legible-javagrade-"))
    try:
        for fname in ("CobolRuntime.java", "ProgramContract.java", "Stage0Program.java"):
            shutil.copy2(ref_dir / fname, gdir / fname)
        harness = expose_grader_hooks((ref_dir / "EquivalenceHarness.java").read_text(encoding="utf-8"))
        (gdir / "EquivalenceHarness.java").write_text(harness, encoding="utf-8")
        (gdir / "HeldoutGrader.java").write_text(HELDOUT_GRADER_JAVA, encoding="utf-8")
        (gdir / "CandidateProgram.java").write_text(cand_text, encoding="utf-8")
        classes = gdir / "classes"
        classes.mkdir()
        java_files = [str(p) for p in sorted(gdir.glob("*.java"))]
        comp = subprocess.run([JAVAC, "-J-XX:-UsePerfData", "-d", str(classes)] + java_files, capture_output=True, text=True, timeout=60)
        if comp.returncode != 0:
            score = {
                "compiles": False,
                "standalone_clean": True,
                "passed_runs": 0,
                "total_runs": HELDOUT_RUNS,
                "pass_rate": 0.0,
                "exact_100pct": False,
                "reason": "javac failed: " + (comp.stderr or comp.stdout)[:500],
            }
            (workdir / "score.json").write_text(json.dumps(score, indent=2), encoding="utf-8")
            return score

        run_res = subprocess.run(
            [JAVA, "-XX:-UsePerfData", "-cp", str(classes), "HeldoutGrader", str(HELDOUT_RUNS), str(HELDOUT_SEED)],
            capture_output=True, text=True, timeout=180,
        )
        stdout = run_res.stdout or ""
        m = re.search(r"HELDOUT_RESULT passed=(\d+) total=(\d+) first_fail_run=(-?\d+)", stdout)
        if not m:
            score = {
                "compiles": True,
                "standalone_clean": True,
                "passed_runs": 0,
                "total_runs": HELDOUT_RUNS,
                "pass_rate": 0.0,
                "exact_100pct": False,
                "reason": "grader crashed: " + (run_res.stderr or stdout)[:500],
            }
        else:
            passed = int(m.group(1))
            total = int(m.group(2))
            diff_m = re.search(r"HELDOUT_FIRST_DIFF (.*)", stdout)
            score = {
                "compiles": True,
                "standalone_clean": True,
                "passed_runs": passed,
                "total_runs": total,
                "pass_rate": passed / total if total else 0.0,
                "exact_100pct": passed == total,
                "first_diff": diff_m.group(1)[:400] if diff_m else None,
            }
        (workdir / "score.json").write_text(json.dumps(score, indent=2), encoding="utf-8")
        return score
    finally:
        shutil.rmtree(gdir, ignore_errors=True)


def run_cmd(args):
    devin = bench.find_devin_binary(args.devin_bin)
    bench.devin_preflight(devin, args.model)
    out = Path(args.out).resolve()
    for workdir in bench.iter_run_dirs(out):
        meta = bench.load_run_meta(workdir)
        if args.condition and meta["condition"] not in args.condition:
            continue
        if args.program and meta["program"] not in args.program:
            continue
        if args.replicate and meta["replicate"] not in args.replicate:
            continue
        res_path = workdir / "run_result.json"
        if res_path.is_file() and not args.overwrite:
            prev = json.loads(res_path.read_text(encoding="utf-8"))
            if not prev.get("error"):
                continue
        try:
            res = run_one_devin(workdir, out, args.devin_bin, args.model, args.timeout)
        except Exception as exc:
            res = {"runner": "devin", "requested_model": args.model, "error": str(exc), "elapsed_seconds": None, "metrics": {}}
        res_path.write_text(json.dumps(res, indent=2), encoding="utf-8")
        sc = grade_one(out, workdir)
        print(f"{meta['program']}/{meta['condition']}/rep{meta['replicate']}: pass_rate={sc['pass_rate']:.4f} exact={sc['exact_100pct']} err={res.get('error')}")


def report_cmd(args):
    out = Path(args.out).resolve()
    rows = []
    for workdir in bench.iter_run_dirs(out):
        meta = bench.load_run_meta(workdir)
        sc = grade_one(out, workdir) if not (workdir / "score.json").is_file() else json.loads((workdir / "score.json").read_text(encoding="utf-8"))
        res = json.loads((workdir / "run_result.json").read_text(encoding="utf-8")) if (workdir / "run_result.json").is_file() else {}
        m = res.get("metrics") or {}
        inp = m.get("input_tokens")
        cached = m.get("cached_tokens")
        rows.append({
            "program": meta["program"],
            "condition": meta["condition"],
            "replicate": meta["replicate"],
            "compiles": sc["compiles"],
            "standalone_clean": sc["standalone_clean"],
            "passed_runs": sc["passed_runs"],
            "total_runs": sc["total_runs"],
            "pass_rate": sc["pass_rate"],
            "exact_100pct": 1.0 if sc["exact_100pct"] else 0.0,
            "input_tokens": inp,
            "cached_tokens": cached,
            "noncached_input_tokens": (inp - cached) if inp is not None and cached is not None else None,
            "output_tokens": m.get("output_tokens"),
            "total_steps": m.get("total_steps"),
            "elapsed_seconds": res.get("elapsed_seconds"),
            "infrastructure_error": res.get("error"),
            "first_diff": sc.get("first_diff") or sc.get("reason"),
            "security_audit": m.get("security_audit"),
        })

    by_cond = collections.defaultdict(list)
    for r in rows:
        if not r["infrastructure_error"]:
            by_cond[r["condition"]].append(r)

    summary_cond = {}
    for cond, crows in sorted(by_cond.items()):
        summary_cond[cond] = {
            "n": len(crows),
            "compile_rate": bench.mean([1.0 if r["compiles"] else 0.0 for r in crows]),
            "heldout_pass_rate_mean": bench.mean([r["pass_rate"] for r in crows]),
            "exact_100pct_rate": bench.mean([r["exact_100pct"] for r in crows]),
            "input_tokens_mean": bench.mean([r["input_tokens"] for r in crows if r["input_tokens"] is not None]),
            "noncached_input_tokens_mean": bench.mean([r["noncached_input_tokens"] for r in crows if r["noncached_input_tokens"] is not None]),
            "output_tokens_mean": bench.mean([r["output_tokens"] for r in crows if r["output_tokens"] is not None]),
            "total_steps_mean": bench.mean([r["total_steps"] for r in crows if r["total_steps"] is not None]),
            "elapsed_seconds_mean": bench.mean([r["elapsed_seconds"] for r in crows if r["elapsed_seconds"] is not None]),
        }

    summary = {"heldout_seed": HELDOUT_SEED, "heldout_runs_per_program": HELDOUT_RUNS, "conditions": summary_cond, "rows": rows}
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    fields = [
        "program", "condition", "replicate", "compiles", "standalone_clean",
        "passed_runs", "total_runs", "pass_rate", "exact_100pct",
        "input_tokens", "cached_tokens", "noncached_input_tokens", "output_tokens",
        "total_steps", "elapsed_seconds", "infrastructure_error",
    ]
    with open(out / "summary.csv", "w", newline="", encoding="utf-8") as fh:
        w = csv.DictWriter(fh, fieldnames=fields, lineterminator="\n")
        w.writeheader()
        for r in rows:
            w.writerow({k: r.get(k) for k in fields})
    print(json.dumps(summary["conditions"], indent=2))


def main():
    p = argparse.ArgumentParser()
    sub = p.add_subparsers(dest="cmd", required=True)
    pp = sub.add_parser("prepare")
    pp.add_argument("--out", required=True)
    pp.add_argument("--legible", default=str(ROOT / "target/release/legible"))
    pp.add_argument("--replicates", type=int, default=2)
    pp.add_argument("--force", action="store_true")
    pp.set_defaults(func=prepare)

    rp = sub.add_parser("run")
    rp.add_argument("--out", required=True)
    rp.add_argument("--devin-bin")
    rp.add_argument("--model", default="swe-2-1-medium")
    rp.add_argument("--condition", action="append")
    rp.add_argument("--program", action="append")
    rp.add_argument("--replicate", type=int, action="append")
    rp.add_argument("--timeout", type=int, default=1800)
    rp.add_argument("--overwrite", action="store_true")
    rp.set_defaults(func=run_cmd)

    rep = sub.add_parser("report")
    rep.add_argument("--out", required=True)
    rep.set_defaults(func=report_cmd)

    args = p.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
