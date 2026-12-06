#!/usr/bin/env python3
"""External-compiler (GnuCOBOL cobc 3.2) benchmark for COBOL -> Java translation.

Fixes all five methodological flaws from the exploratory Stage-0 benchmark:
  1. External oracle: Native GnuCOBOL (`cobc 3.2.0`) is the sole ground-truth judge
     for BOTH Stage0Program and CandidateProgram (zero self-grading circularity).
  2. Zero holdout contamination: Compiler frozen at git commit `a8ed015` before
     cloning/selecting these three untouched programs (`COMP-FARES`, `DATEUTIL`, `OFACSCRN`).
  3. Valid-domain inputs only: Generated via `makeContext(seed, true)` (no 0x00/0xFF
     undefined-behavior bytes in PIC 9 / COMP-3 fields).
  4. Fair smoke tests in BOTH conditions: Both `raw` and `legible` receive `SmokeTests.java`
     with 5 real `cobc`-generated input/output cases; 200 held-out `cobc` cases (`seed=99999`)
     live outside the workspace in `_oracle/` (denied by sandbox permissions).
  5. Controlled 2-worker execution & explicit prompt notice that web tools are disabled.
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
import tempfile
import time

spec = importlib.util.spec_from_file_location("run_benchmark", Path(__file__).with_name("run_benchmark.py"))
bench = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bench)

ROOT = Path(__file__).resolve().parents[1]
COBC_BIN = "/tmp/legible-cobc-env/bin/cobc"
JAVAC = "/opt/homebrew/opt/openjdk/bin/javac" if Path("/opt/homebrew/opt/openjdk/bin/javac").exists() else "javac"
JAVA = "/opt/homebrew/opt/openjdk/bin/java" if Path("/opt/homebrew/opt/openjdk/bin/java").exists() else "java"

SMOKE_SEED = 42
SMOKE_RUNS = 5
HELDOUT_SEED = 99999
HELDOUT_RUNS = 200

UNTOUCHED_PROGRAMS = {
    "COMP-FARES": {
        "source": ROOT / "corpora/airline-cobol/src/COMP-FARES.cbl",
        "copy_paths": [ROOT / "corpora/airline-cobol/src"],
        "source_format": "free",
        "cobc_flags": ["-free"],
        "repo": "DaherDjama/COBOL-Enterprise-Transaction-Engine",
    },
    "DATEUTIL": {
        "source": ROOT / "corpora/core-banking/src/cobol/common/DATEUTIL.cbl",
        "copy_paths": [ROOT / "corpora/core-banking/src/copybooks"],
        "source_format": "fixed",
        "cobc_flags": ["-fixed"],
        "repo": "blulas/core-banking-cobol-demo",
    },
    "OFACSCRN": {
        "source": ROOT / "corpora/core-banking/src/cobol/rules/OFACSCRN.cbl",
        "copy_paths": [ROOT / "corpora/core-banking/src/copybooks"],
        "source_format": "fixed",
        "cobc_flags": ["-fixed"],
        "repo": "blulas/core-banking-cobol-demo",
    },
}

CANDIDATE_STUB = """import java.math.BigDecimal;

public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    // Implement clean, standalone, idiomatic Java matching GnuCOBOL behavior.
    throw new UnsupportedOperationException("CandidateProgram not yet implemented");
  }
}
"""


def tool_env():
    env = dict(os.environ)
    env["DEVELOPER_DIR"] = "/Library/Developer/CommandLineTools"
    env["SDKROOT"] = "/Library/Developer/CommandLineTools/SDKs/MacOSX15.sdk"
    env["PATH"] = f"/tmp/legible-cobc-env/bin:/opt/homebrew/opt/openjdk/bin:{Path.home() / '.cargo/bin'}:{env.get('PATH', '')}"
    env["JAVA_TOOL_OPTIONS"] = "-XX:-UsePerfData"
    return env


def strip_codec_from_contract(contract_text):
    marker = "/** Typed boundary codec"
    idx = contract_text.find(marker)
    if idx < 0:
        idx = contract_text.find("final class Codec")
    return contract_text[:idx].rstrip() + "\n" if idx >= 0 else contract_text


def strip_java_comments_and_strings(source):
    pattern = re.compile(r'//.*?$|/\*.*?\*/|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'', re.S | re.M)
    return pattern.sub(" ", source)


def check_standalone_clean(candidate_text):
    cleaned = strip_java_comments_and_strings(candidate_text)
    for token, reason in [
        ("Stage0Program", "references Stage0Program"),
        ("PerformFrame", "copies Stage0 PerformFrame state machine"),
        ("ExecState", "copies Stage0 ExecState"),
        ("runRange(", "copies Stage0 runRange dispatcher"),
        ("st.mem(", "copies Stage0 st.mem raw key dispatcher"),
    ]:
        if token in cleaned:
            return False, reason
    return True, None


def build_cobc_driver(program, params, src_path, copy_paths, cobc_flags, out_bin):
    total_hex = sum(p["byte_length"] * 2 for p in params) + max(0, len(params) - 1)
    decls = "\n".join(f"    static unsigned char b{i}[{p['byte_length']}];" for i, p in enumerate(params))
    decode_blocks = []
    cursor_expr = "0"
    for i, p in enumerate(params):
        L = p["byte_length"]
        decode_blocks.append(f"""        for (int i = 0; i < {L}; i++) {{
            b{i}[i] = (unsigned char)((nib(line[{cursor_expr} + i * 2]) << 4) | nib(line[{cursor_expr} + i * 2 + 1]));
        }}""")
        cursor_expr = f"({cursor_expr} + {L * 2} + 1)"
    argv_items = ", ".join(f"b{i}" for i in range(len(params)))
    encode_blocks = []
    for i, p in enumerate(params):
        L = p["byte_length"]
        if i > 0:
            encode_blocks.append('        putchar(\'|\');')
        encode_blocks.append(f"""        for (int i = 0; i < {L}; i++) {{
            putchar(HEX[b{i}[i] >> 4]);
            putchar(HEX[b{i}[i] & 0x0f]);
        }}""")

    c_code = f"""#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <libcob.h>

static inline unsigned int nib(char c) {{
    if (c >= '0' && c <= '9') return (unsigned int)(c - '0');
    if (c >= 'a' && c <= 'f') return (unsigned int)(c - 'a' + 10);
    if (c >= 'A' && c <= 'F') return (unsigned int)(c - 'A' + 10);
    return 0;
}}

int main(void) {{
    static const char HEX[] = "0123456789abcdef";
    cob_init(0, NULL);
    cob_call_union u;
    u.funcvoid = cob_resolve("{program}");
    if (!u.funcvoid) {{ fprintf(stderr, "cob_resolve failed\\n"); return 2; }}
    static char line[{total_hex + 256}];
{decls}
    while (fgets(line, sizeof(line), stdin)) {{
        size_t n = strlen(line);
        while (n > 0 && (line[n - 1] == '\\n' || line[n - 1] == '\\r')) line[--n] = 0;
        if (n < {total_hex}) continue;
{chr(10).join(decode_blocks)}
        cob_get_global_ptr()->cob_call_params = {len(params)};
        int rc = u.funcint({argv_items});
{chr(10).join(encode_blocks)}
        printf(":%d\\n", rc);
    }}
    return 0;
}}
"""
    c_file = out_bin.with_suffix(".c")
    c_file.write_text(c_code, encoding="utf-8")
    cmd = [COBC_BIN, "-x"] + list(cobc_flags)
    for cp in copy_paths:
        cmd.extend(["-I", str(cp)])
    cmd.extend([str(c_file), str(src_path), "-o", str(out_bin)])
    subprocess.run(cmd, check=True, env=tool_env())


def generate_cobc_dataset(program, ref_dir, cobc_bin_path, params, seed, count):
    # Use EquivalenceHarness.makeContext(runSeed, true) to generate valid-domain inputs,
    # clamping OFACSCRN SDN-COUNT (first 4 ASCII digits of SDN-TABLE) to 0..8 so table scans
    # exercise real match/non-match paths cleanly without scanning 1,000 blank entries.
    eh_path = ref_dir / "EquivalenceHarness.java"
    eh_orig = eh_path.read_text(encoding="utf-8")
    get_lines = []
    for i, p in enumerate(params):
        get_lines.append(f'      byte[] in{i} = ctx.arg({i}, "{p["name"]}", {p["byte_length"]}).clone();')
        if program == "OFACSCRN" and p["name"] == "SDN-TABLE":
            get_lines.append('      int cnt = (int) Math.floorMod(runSeed >>> 12, 9L);')
            get_lines.append('      String cs = String.format(java.util.Locale.ROOT, "%04d", cnt);')
            get_lines.append('      for (int k = 0; k < 4; k++) in1[k] = (byte) cs.charAt(k);')
            get_lines.append('      System.arraycopy(in1, 0, ctx.arg(1, "SDN-TABLE", 179517), 0, 4);')
    join_in = ' + "|" + '.join(f"CobolRuntime.hex(in{i})" for i in range(len(params)))
    join_s0 = ' + "|" + '.join(f'CobolRuntime.hex(ctx.arg({i}, "{p["name"]}", {p["byte_length"]}))' for i in range(len(params)))

    tmp_dir = Path(tempfile.mkdtemp(prefix="legible-dataset-"))
    try:
        for fn in ("CobolRuntime.java", "ProgramContract.java", "Stage0Program.java", "CandidateProgram.java"):
            shutil.copy2(ref_dir / fn, tmp_dir / fn)
        method_src = f"""  public static void dumpValidInputsAndStage0(int runs, long seed) {{
    for (int run = 0; run < runs; run++) {{
      long runSeed = HostEnv.mix(seed + run * 0x9e3779b97f4a7c15L);
      ProgramContext ctx = makeContext(runSeed, true);
{chr(10).join(get_lines)}
      new Stage0Program().execute(ctx);
      System.out.println(({join_in}) + " " + ({join_s0}) + ":" + ctx.returnCode);
    }}
  }}
  private static ProgramContext makeContext("""
        injected = re.sub(r"private static ProgramContext makeContext\(", method_src, eh_orig, count=1)
        (tmp_dir / "EquivalenceHarness.java").write_text(injected, encoding="utf-8")
        (tmp_dir / "DumpMain.java").write_text(
            "public final class DumpMain { public static void main(String[] a) { EquivalenceHarness.dumpValidInputsAndStage0(Integer.parseInt(a[0]), Long.parseLong(a[1])); } }\n",
            encoding="utf-8",
        )
        classes = tmp_dir / "classes"
        classes.mkdir()
        subprocess.run([JAVAC, "-J-XX:-UsePerfData", "-d", str(classes)] + [str(p) for p in tmp_dir.glob("*.java")], check=True, env=tool_env())
        out_lines = subprocess.run(
            [JAVA, "-XX:-UsePerfData", "-cp", str(classes), "DumpMain", str(count), str(seed)],
            capture_output=True, text=True, check=True, env=tool_env(),
        ).stdout.splitlines()
        inputs = [ln.split()[0] for ln in out_lines]
        stage0_outs = [ln.split()[1] for ln in out_lines]
        cobc_outs = subprocess.run(
            [str(cobc_bin_path)],
            input="\n".join(inputs) + "\n",
            capture_output=True, text=True, check=True, env=tool_env(),
        ).stdout.splitlines()
        assert len(cobc_outs) == count, (program, len(cobc_outs), count)
        cases = []
        for idx in range(count):
            cases.append({
                "index": idx,
                "input_hex": inputs[idx],
                "cobc_output": cobc_outs[idx],
                "stage0_output": stage0_outs[idx],
            })
        return cases
    finally:
        shutil.rmtree(tmp_dir, ignore_errors=True)


def make_smoke_tests_java(params):
    param_setup = []
    param_check = []
    for i, p in enumerate(params):
        param_setup.append(f'      ctx.linkage.put("{p["name"]}", decodeHex(inParts[{i}], {p["byte_length"]}));')
        param_check.append(
            f'      byte[] exp{i} = decodeHex(outParts[{i}], {p["byte_length"]});\n'
            f'      byte[] act{i} = ctx.arg({i}, "{p["name"]}", {p["byte_length"]});\n'
            f'      if (!java.util.Arrays.equals(exp{i}, act{i})) {{\n'
            f'        ok = false;\n'
            f'        System.out.println("SMOKE FAIL case " + c + " param {p["name"]} firstDiffByte=" + firstDiff(exp{i}, act{i}));\n'
            f'      }}'
        )

    return f"""import java.nio.file.*;
import java.util.*;

/**
 * 5 golden input/output smoke cases in `smoke_cases.txt` generated by compiling
 * the original COBOL with GnuCOBOL 3.2 (`cobc`). Run:
 *   javac -J-XX:-UsePerfData -d classes *.java && java -XX:-UsePerfData -cp classes SmokeTests
 */
public final class SmokeTests {{
  private static int nib(char c) {{
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return 0;
  }}

  private static byte[] decodeHex(String hex, int byteLen) {{
    byte[] out = new byte[byteLen];
    Arrays.fill(out, (byte) ' ');
    int n = Math.min(byteLen, hex.length() / 2);
    for (int i = 0; i < n; i++) {{
      out[i] = (byte) ((nib(hex.charAt(i * 2)) << 4) | nib(hex.charAt(i * 2 + 1)));
    }}
    return out;
  }}

  private static int firstDiff(byte[] a, byte[] b) {{
    int n = Math.min(a.length, b.length);
    for (int i = 0; i < n; i++) if (a[i] != b[i]) return i;
    return a.length == b.length ? -1 : n;
  }}

  public static void main(String[] args) throws Exception {{
    List<String> lines = Files.readAllLines(Path.of("smoke_cases.txt"));
    int passed = 0;
    int c = 0;
    for (String line : lines) {{
      if (line.trim().isEmpty()) continue;
      int sp = line.indexOf(' ');
      String[] inParts = line.substring(0, sp).split("\\\\|", -1);
      String expFull = line.substring(sp + 1);
      int colon = expFull.lastIndexOf(':');
      String[] outParts = expFull.substring(0, colon).split("\\\\|", -1);
      int expectedRc = Integer.parseInt(expFull.substring(colon + 1));
      ProgramContext ctx = new ProgramContext();
{chr(10).join(param_setup)}
      new CandidateProgram().execute(ctx);
      boolean ok = true;
{chr(10).join(param_check)}
      if (ctx.returnCode != expectedRc) {{
        ok = false;
        System.out.println("SMOKE FAIL case " + c + " returnCode expected=" + expectedRc + " actual=" + ctx.returnCode);
      }}
      if (ok) passed++;
      c++;
    }}
    System.out.println("SMOKE_SUMMARY passed=" + passed + "/" + c);
    if (passed != c) System.exit(1);
  }}
}}
"""


def build_prompt(program, condition, manifest):
    linkage_names = [f"{p['ordinal']}: {p['name']} ({p['byte_length']} bytes)" for p in manifest.get("linkage_params", [])]
    common = f"""Target file to edit: `CandidateProgram.java` (implementing `ProgramContract.execute(ProgramContext ctx)`).

Environment & Contract:
- Web and network tools (`web_search`, `webfetch`, `curl`) are disabled in this sandbox; do NOT call them.
- OpenJDK 24 `javac` and `java` are on `PATH` (`/opt/homebrew/opt/openjdk/bin`; pass `-J-XX:-UsePerfData` to `javac` and `-XX:-UsePerfData` to `java`).
- Linkage parameters (`PROCEDURE DIVISION USING`): {', '.join(linkage_names)} — access via `ctx.arg(index, "<NAME>", byteLen)`.
- Return code (`RETURN-CODE`): `ctx.returnCode` (int, default 0).
- `SmokeTests.java` is provided in this directory with 5 real input/output cases generated by **GnuCOBOL 3.2 (`cobc`)**:
    `javac -J-XX:-UsePerfData -d classes *.java && java -XX:-UsePerfData -cp classes SmokeTests`
- Grading evaluates ONLY your `CandidateProgram.java` against **200 held-out valid inputs generated and executed by native GnuCOBOL 3.2 (`cobc`)**!

Strict rules:
- Write clean, structured, human-readable Java methods and variables in `CandidateProgram.java`.
- Do NOT reference `Stage0Program` and do NOT copy/emit a `switch (pc)` / `PerformFrame` / `ExecState` / `runRange(` / `st.mem(` paragraph state machine.
- Do NOT modify `CobolRuntime.java`, `ProgramContract.java`, or `SmokeTests.java`."""

    if condition == "raw":
        materials = (
            f"Available materials: raw COBOL source at `src/{program}.cbl`, copybooks under `copybooks/`, "
            "`CobolRuntime.java`, `ProgramContract.java`, `SmokeTests.java` (5 real `cobc` golden cases), and starter `CandidateProgram.java`. "
            "No Legible binary, manifest, or Stage-0 translation is available in this condition."
        )
    elif condition == "legible":
        materials = (
            f"Available materials: raw COBOL source at `src/{program}.cbl`, copybooks under `copybooks/`, "
            "`CobolRuntime.java`, `ProgramContract.java` (including typed `Codec`), `manifest.json` (exact byte offsets, PICs, COMP-3/REDEFINES layouts), "
            "`Stage0Program.java` (deterministic Stage-0 Java translation), `EquivalenceHarness.java`, `SmokeTests.java` (5 real `cobc` golden cases), and `tools/legible`.\n"
            "Workflow:\n"
            "1. Use `manifest.json` and `Stage0Program.java` for exact byte offsets and mechanical rules, and check both `SmokeTests` (real `cobc` outputs!) and:\n"
            "     `tools/legible verify-java --dir . --runs 300 --seed 1 --valid-only --standalone-candidate`\n"
            "2. If `SmokeTests` (`cobc`) ever disagrees with `Stage0Program`, trust `cobc` (`SmokeTests`) and the COBOL source — remember `cobc` is the final judge!"
        )
    else:
        raise ValueError(condition)

    return f"""You are translating an unseen COBOL module (`{program}`) into clean, standalone Java that is bit-for-bit behaviorally equivalent to compiled GnuCOBOL (`cobc 3.2`).

{materials}

{common}
"""


def resolved_copybooks(legible_bin, source, copy_paths, source_format):
    cmd = [str(legible_bin), str(source), "--source-format", source_format, "--select", "copies", "--format", "jsonl"]
    for cp in copy_paths:
        cmd.extend(["--copy-path", str(cp)])
    proc = subprocess.run(cmd, capture_output=True, text=True, check=True, env=tool_env())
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

    git_sha = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip()
    oracle_meta = {"compiler_frozen_sha": git_sha, "cobc_version": "3.2.0", "programs": {}}

    for program, info in UNTOUCHED_PROGRAMS.items():
        ref_dir = out / "_oracle" / program / "ref_java"
        ref_dir.mkdir(parents=True)
        cmd = [str(legible), "translate", str(info["source"]), "--to", "java", "--out-dir", str(ref_dir), "--source-format", info["source_format"]]
        for cp in info["copy_paths"]:
            cmd.extend(["--copy-path", str(cp)])
        subprocess.run(cmd, check=True, env=tool_env(), stdout=subprocess.PIPE)
        manifest = json.loads((ref_dir / "manifest.json").read_text(encoding="utf-8"))
        params = manifest["linkage_params"]

        cobc_bin = out / "_oracle" / program / f"cobc_{program}"
        build_cobc_driver(program, params, info["source"], info["copy_paths"], info["cobc_flags"], cobc_bin)

        smoke_cases = generate_cobc_dataset(program, ref_dir, cobc_bin, params, SMOKE_SEED, SMOKE_RUNS)
        heldout_cases = generate_cobc_dataset(program, ref_dir, cobc_bin, params, HELDOUT_SEED, HELDOUT_RUNS)
        (out / "_oracle" / program / "heldout_cobc.json").write_text(json.dumps(heldout_cases), encoding="utf-8")

        s0_exact = sum(
            1 for c in heldout_cases
            if c["stage0_output"] == c["cobc_output"]
        )
        s0_bytes = sum(
            1 for c in heldout_cases
            if c["stage0_output"].split(":")[0] == c["cobc_output"].split(":")[0]
        )
        oracle_meta["programs"][program] = {
            "repo": info["repo"],
            "lines": manifest["lines"],
            "stage0_vs_cobc_exact_runs": s0_exact,
            "stage0_vs_cobc_bytes_runs": s0_bytes,
            "heldout_total": HELDOUT_RUNS,
            "stage0_vs_cobc_pass_rate": s0_exact / HELDOUT_RUNS,
        }
        print(f"[oracle] {program:12s}: frozen Stage0 vs cobc = {s0_exact}/{HELDOUT_RUNS} ({s0_exact/HELDOUT_RUNS*100:.1f}%)")

        smoke_java = make_smoke_tests_java(params)
        smoke_txt = "\n".join(f"{c['input_hex']} {c['cobc_output']}" for c in smoke_cases) + "\n"
        copies = resolved_copybooks(legible, info["source"], info["copy_paths"], info["source_format"])

        for condition in ("raw", "legible"):
            for rep in range(1, args.replicates + 1):
                wdir = out / program / condition / f"rep{rep}"
                (wdir / "src").mkdir(parents=True)
                (wdir / "copybooks").mkdir(parents=True)
                shutil.copy2(info["source"], wdir / "src" / f"{program}.cbl")
                for cp_file in copies:
                    shutil.copy2(cp_file, wdir / "copybooks" / cp_file.name)
                shutil.copy2(ref_dir / "CobolRuntime.java", wdir / "CobolRuntime.java")
                (wdir / "SmokeTests.java").write_text(smoke_java, encoding="utf-8")
                (wdir / "smoke_cases.txt").write_text(smoke_txt, encoding="utf-8")
                if condition == "raw":
                    raw_contract = strip_codec_from_contract((ref_dir / "ProgramContract.java").read_text(encoding="utf-8"))
                    (wdir / "ProgramContract.java").write_text(raw_contract, encoding="utf-8")
                else:
                    shutil.copy2(ref_dir / "ProgramContract.java", wdir / "ProgramContract.java")
                    shutil.copy2(ref_dir / "Stage0Program.java", wdir / "Stage0Program.java")
                    shutil.copy2(ref_dir / "EquivalenceHarness.java", wdir / "EquivalenceHarness.java")
                    shutil.copy2(ref_dir / "manifest.json", wdir / "manifest.json")
                    (wdir / "tools").mkdir()
                    shutil.copy2(legible, wdir / "tools" / "legible")
                (wdir / "CandidateProgram.java").write_text(CANDIDATE_STUB, encoding="utf-8")
                prompt = build_prompt(program, condition, manifest)
                (wdir / "prompt.md").write_text(prompt, encoding="utf-8")
                meta = {
                    "program": program,
                    "condition": condition,
                    "replicate": rep,
                    "compiler_frozen_sha": git_sha,
                    "prompt_sha256": hashlib.sha256(prompt.encode()).hexdigest(),
                    "source_sha256": bench.sha256_file(wdir / "src" / f"{program}.cbl"),
                }
                (wdir / "run_meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    (out / "_oracle" / "oracle_meta.json").write_text(json.dumps(oracle_meta, indent=2), encoding="utf-8")
    print(f"prepared {len(UNTOUCHED_PROGRAMS) * 2 * args.replicates} runs under {out}")


COBC_GRADER_TEMPLATE = """import java.io.*;
import java.util.*;

public final class CobcHeldoutGrader {{
  private static int nib(char c) {{
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return 0;
  }}
  private static byte[] unhex(String s) {{
    byte[] out = new byte[s.length() / 2];
    for (int i = 0; i < out.length; i++) {{
      out[i] = (byte) ((nib(s.charAt(i * 2)) << 4) | nib(s.charAt(i * 2 + 1)));
    }}
    return out;
  }}
  public static void main(String[] args) throws Exception {{
    int passed = 0;
    int total = 0;
    String firstDiff = "";
    try (BufferedReader br = new BufferedReader(new FileReader(args[0]))) {{
      String line;
      while ((line = br.readLine()) != null) {{
        if (line.isEmpty()) continue;
        int sp = line.indexOf(' ');
        String[] inParts = line.substring(0, sp).split("\\\\|", -1);
        String expFull = line.substring(sp + 1);
        int colon = expFull.lastIndexOf(':');
        String[] expParts = expFull.substring(0, colon).split("\\\\|", -1);
        int expRc = Integer.parseInt(expFull.substring(colon + 1));

        ProgramContext ctx = new ProgramContext();
{param_load}
        String err = "";
        try {{
          new CandidateProgram().execute(ctx);
        }} catch (Throwable t) {{
          err = t.getClass().getName() + ":" + t.getMessage();
        }}
        boolean ok = err.isEmpty() && ctx.returnCode == expRc;
        String diffDetail = err.isEmpty() ? "" : ("exception=" + err);
{param_compare}
        if (ok) {{
          passed++;
        }} else if (firstDiff.isEmpty()) {{
          firstDiff = "case=" + total + " " + diffDetail + (ctx.returnCode != expRc ? (" rc exp=" + expRc + " act=" + ctx.returnCode) : "");
        }}
        total++;
      }}
    }}
    System.out.println("COBC_GRADE passed=" + passed + " total=" + total);
    if (!firstDiff.isEmpty()) System.out.println("COBC_DIFF " + firstDiff);
  }}
}}
"""


def grade_against_cobc(out_root, workdir):
    meta = bench.load_run_meta(workdir)
    program = meta["program"]
    oracle_dir = Path(out_root) / "_oracle" / program
    ref_dir = oracle_dir / "ref_java"
    manifest = json.loads((ref_dir / "manifest.json").read_text(encoding="utf-8"))
    params = manifest["linkage_params"]
    heldout_cases = json.loads((oracle_dir / "heldout_cobc.json").read_text(encoding="utf-8"))

    cand_path = workdir / "CandidateProgram.java"
    if not cand_path.is_file():
        sc = {"compiles": False, "standalone_clean": False, "passed_runs": 0, "total_runs": len(heldout_cases), "pass_rate": 0.0, "exact_100pct": False, "reason": "missing CandidateProgram.java"}
        (workdir / "score.json").write_text(json.dumps(sc, indent=2), encoding="utf-8")
        return sc

    cand_text = cand_path.read_text(encoding="utf-8", errors="replace")
    clean_ok, clean_reason = check_standalone_clean(cand_text)
    if not clean_ok:
        sc = {"compiles": False, "standalone_clean": False, "passed_runs": 0, "total_runs": len(heldout_cases), "pass_rate": 0.0, "exact_100pct": False, "reason": clean_reason}
        (workdir / "score.json").write_text(json.dumps(sc, indent=2), encoding="utf-8")
        return sc

    gdir = Path(tempfile.mkdtemp(prefix="legible-cobcgrade-"))
    try:
        for fn in ("CobolRuntime.java", "ProgramContract.java"):
            shutil.copy2(ref_dir / fn, gdir / fn)
        (gdir / "CandidateProgram.java").write_text(cand_text, encoding="utf-8")

        param_load = "\n".join(
            f'        ctx.linkage.put("{p["name"]}", unhex(inParts[{i}]));'
            for i, p in enumerate(params)
        )
        param_compare = "\n".join(
            f'        byte[] act{i} = ctx.arg({i}, "{p["name"]}", {p["byte_length"]});\n'
            f'        byte[] exp{i} = unhex(expParts[{i}]);\n'
            f'        if (!Arrays.equals(act{i}, exp{i})) {{\n'
            f'          ok = false;\n'
            f'          for (int k = 0; k < exp{i}.length; k++) if (act{i}[k] != exp{i}[k]) {{ diffDetail += " {p["name"]}@" + k + " exp=" + String.format("%02x", exp{i}[k]) + " act=" + String.format("%02x", act{i}[k]); break; }}\n'
            f'        }}'
            for i, p in enumerate(params)
        )
        (gdir / "CobcHeldoutGrader.java").write_text(
            COBC_GRADER_TEMPLATE.format(param_load=param_load, param_compare=param_compare),
            encoding="utf-8",
        )
        cases_txt = gdir / "cases.txt"
        cases_txt.write_text(
            "\n".join(f"{c['input_hex']} {c['cobc_output']}" for c in heldout_cases) + "\n",
            encoding="utf-8",
        )
        classes = gdir / "classes"
        classes.mkdir()
        comp = subprocess.run(
            [JAVAC, "-J-XX:-UsePerfData", "-d", str(classes)] + [str(p) for p in sorted(gdir.glob("*.java"))],
            capture_output=True, text=True, timeout=60, env=tool_env(),
        )
        if comp.returncode != 0:
            sc = {"compiles": False, "standalone_clean": True, "passed_runs": 0, "total_runs": len(heldout_cases), "pass_rate": 0.0, "exact_100pct": False, "reason": "javac failed: " + (comp.stderr or comp.stdout)[:400]}
            (workdir / "score.json").write_text(json.dumps(sc, indent=2), encoding="utf-8")
            return sc

        res = subprocess.run(
            [JAVA, "-XX:-UsePerfData", "-cp", str(classes), "CobcHeldoutGrader", str(cases_txt)],
            capture_output=True, text=True, timeout=120, env=tool_env(),
        )
        m = re.search(r"COBC_GRADE passed=(\d+) total=(\d+)", res.stdout or "")
        if not m:
            sc = {"compiles": True, "standalone_clean": True, "passed_runs": 0, "total_runs": len(heldout_cases), "pass_rate": 0.0, "exact_100pct": False, "reason": "grader error: " + (res.stderr or res.stdout)[:400]}
        else:
            passed, total = int(m.group(1)), int(m.group(2))
            dm = re.search(r"COBC_DIFF (.*)", res.stdout or "")
            sc = {
                "compiles": True,
                "standalone_clean": True,
                "passed_runs": passed,
                "total_runs": total,
                "pass_rate": passed / total if total else 0.0,
                "exact_100pct": passed == total,
                "first_diff": dm.group(1)[:400] if dm else None,
            }
        (workdir / "score.json").write_text(json.dumps(sc, indent=2), encoding="utf-8")
        return sc
    finally:
        shutil.rmtree(gdir, ignore_errors=True)


def run_one_devin(workdir, output_root, devin_bin, model, timeout_seconds=1800):
    devin = bench.find_devin_binary(devin_bin)
    version_res = bench.run_plain_command([devin, "version"], timeout=15)
    devin_version = (version_res.stdout or version_res.stderr).strip()
    started = time.time()
    staging_parent = Path(tempfile.mkdtemp(prefix="legible-cobcbench-"))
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
        env = tool_env()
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
        sc = grade_against_cobc(out, workdir)
        print(f"{meta['program']}/{meta['condition']}/rep{meta['replicate']}: cobc_pass_rate={sc['pass_rate']:.4f} exact={sc['exact_100pct']} err={res.get('error')}")


def report_cmd(args):
    out = Path(args.out).resolve()
    oracle_meta = json.loads((out / "_oracle" / "oracle_meta.json").read_text(encoding="utf-8"))
    rows = []
    for workdir in bench.iter_run_dirs(out):
        meta = bench.load_run_meta(workdir)
        sc = grade_against_cobc(out, workdir) if not (workdir / "score.json").is_file() else json.loads((workdir / "score.json").read_text(encoding="utf-8"))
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
            "cobc_pass_rate": sc["pass_rate"],
            "cobc_exact_100pct": 1.0 if sc["exact_100pct"] else 0.0,
            "input_tokens": inp,
            "cached_tokens": cached,
            "noncached_input_tokens": (inp - cached) if inp is not None and cached is not None else None,
            "output_tokens": m.get("output_tokens"),
            "total_steps": m.get("total_steps"),
            "elapsed_seconds": res.get("elapsed_seconds"),
            "served_model_names": m.get("served_model_names"),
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
            "cobc_heldout_pass_rate_mean": bench.mean([r["cobc_pass_rate"] for r in crows]),
            "cobc_exact_100pct_rate": bench.mean([r["cobc_exact_100pct"] for r in crows]),
            "input_tokens_mean": bench.mean([r["input_tokens"] for r in crows if r["input_tokens"] is not None]),
            "noncached_input_tokens_mean": bench.mean([r["noncached_input_tokens"] for r in crows if r["noncached_input_tokens"] is not None]),
            "output_tokens_mean": bench.mean([r["output_tokens"] for r in crows if r["output_tokens"] is not None]),
            "total_steps_mean": bench.mean([r["total_steps"] for r in crows if r["total_steps"] is not None]),
            "elapsed_seconds_mean": bench.mean([r["elapsed_seconds"] for r in crows if r["elapsed_seconds"] is not None]),
        }

    summary = {
        "oracle": "GnuCOBOL cobc 3.2.0 native executable",
        "oracle_meta": oracle_meta,
        "smoke_seed": SMOKE_SEED,
        "smoke_runs_given_to_both": SMOKE_RUNS,
        "heldout_seed": HELDOUT_SEED,
        "heldout_runs_per_program": HELDOUT_RUNS,
        "conditions": summary_cond,
        "rows": rows,
    }
    (out / "summary.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    fields = [
        "program", "condition", "replicate", "compiles", "standalone_clean",
        "passed_runs", "total_runs", "cobc_pass_rate", "cobc_exact_100pct",
        "input_tokens", "cached_tokens", "noncached_input_tokens", "output_tokens",
        "total_steps", "elapsed_seconds", "infrastructure_error",
    ]
    with open(out / "summary.csv", "w", newline="", encoding="utf-8") as fh:
        w = csv.DictWriter(fh, fieldnames=fields, lineterminator="\n")
        w.writeheader()
        for r in rows:
            w.writerow({k: r.get(k) for k in fields})
    print(json.dumps({"oracle_meta": oracle_meta, "conditions": summary_cond}, indent=2))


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
    rp.add_argument("--model", default="swe-2-1-high")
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
