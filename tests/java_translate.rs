use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn temp_dir(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = repo_root().join("target").join("tmp").join(format!(
        "java-translate-{name}-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn legible_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_legible") {
        return PathBuf::from(path);
    }
    let debug = repo_root().join("target/debug/legible");
    if debug.exists() {
        debug
    } else {
        repo_root().join("target/release/legible")
    }
}

fn java_tool(name: &str) -> String {
    let homebrew = PathBuf::from(format!("/opt/homebrew/opt/openjdk/bin/{name}"));
    if homebrew.exists() {
        homebrew.to_string_lossy().to_string()
    } else {
        name.to_string()
    }
}

fn run(mut command: Command) -> Output {
    command
        .output()
        .unwrap_or_else(|err| panic!("failed to run {:?}: {err}", command))
}

fn translate(program: &Path, out_dir: &Path) -> Output {
    run({
        let mut command = Command::new(legible_bin());
        command
            .arg("translate")
            .arg(program)
            .arg("--to")
            .arg("java")
            .arg("--out-dir")
            .arg(out_dir)
            .arg("--source-format")
            .arg("fixed");
        command
    })
}

fn translate_black_box(program: &Path, out_dir: &Path) -> Output {
    run({
        let mut command = Command::new(legible_bin());
        command
            .arg("translate")
            .arg(program)
            .arg("--to")
            .arg("java")
            .arg("--out-dir")
            .arg(out_dir)
            .arg("--source-format")
            .arg("fixed")
            .arg("--black-box")
            .arg("--javac")
            .arg(java_tool("javac"))
            .arg("--jar")
            .arg(java_tool("jar"));
        command
    })
}

fn verify_java(out_dir: &Path, runs: u32, standalone: bool) -> Output {
    let mut command = Command::new(legible_bin());
    command
        .arg("verify-java")
        .arg("--dir")
        .arg(out_dir)
        .arg("--runs")
        .arg(runs.to_string())
        .arg("--javac")
        .arg(java_tool("javac"))
        .arg("--java")
        .arg(java_tool("java"));
    if standalone {
        command.arg("--standalone-candidate");
    }
    run(command)
}

fn assert_success(output: &Output, context: &str) {
    assert!(
        output.status.success(),
        "{context}\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn compile_and_run_driver(
    test_dir: &Path,
    out_dir: &Path,
    driver_name: &str,
    driver_source: &str,
) -> String {
    let driver = test_dir.join(format!("{driver_name}.java"));
    fs::write(&driver, driver_source).unwrap();
    let driver_classes = test_dir.join("driver-classes");
    fs::create_dir_all(&driver_classes).unwrap();
    let classes = out_dir.join("classes");
    let compile = run({
        let mut command = Command::new(java_tool("javac"));
        command
            .arg("-J-XX:-UsePerfData")
            .arg("-cp")
            .arg(&classes)
            .arg("-d")
            .arg(&driver_classes)
            .arg(&driver);
        command
    });
    assert_success(&compile, "driver javac failed");
    let run_output = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(format!(
                "{}:{}",
                driver_classes.display(),
                classes.display()
            ))
            .arg(driver_name);
        command
    });
    assert_success(&run_output, "driver java failed");
    String::from_utf8_lossy(&run_output.stdout).to_string()
}

fn manifest_object<'a>(manifest: &'a str, name: &str) -> &'a str {
    let name_pos = manifest
        .find(&format!("\"name\":\"{name}\""))
        .unwrap_or_else(|| panic!("manifest item {name} missing"));
    let start = manifest[..name_pos].rfind('{').unwrap();
    let end = manifest[name_pos..].find('}').unwrap() + name_pos + 1;
    &manifest[start..end]
}

const NASTY_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. NASTY.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-UNUSED PIC X.
       LINKAGE SECTION.
       01  LK-PARAMS.
           05  LK-A PIC S9(5)V99 COMP-3.
           05  LK-B PIC S9(5)V99 COMP-3.
           05  LK-RESULT-PACKED PIC S9(5)V99 COMP-3.
           05  LK-RESULT-RAW REDEFINES LK-RESULT-PACKED PIC X(4).
           05  LK-RESULT-DISPLAY PIC S9(4)V99.
           05  LK-RESULT-BINARY PIC S9(4) COMP.
           05  LK-ALPHA PIC X(5).
           05  LK-TABLE.
               10  LK-ENTRY PIC 9(2) OCCURS 5 TIMES.
       PROCEDURE DIVISION USING LK-PARAMS.
       MAIN.
           ADD LK-A TO LK-B GIVING LK-RESULT-PACKED
           DIVIDE LK-A BY LK-B GIVING LK-RESULT-PACKED
           DIVIDE LK-A BY LK-B GIVING LK-RESULT-DISPLAY ROUNDED
           MULTIPLY LK-A BY -1 GIVING LK-RESULT-BINARY
           MOVE LK-RESULT-RAW TO LK-ALPHA
           MOVE 7 TO LK-ENTRY(3)
           ADD 1 TO LK-ENTRY(3)
           GOBACK.
"#;

const NASTY_CANDIDATE: &str = r#"import java.math.BigDecimal;

public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    byte[] p = ctx.arg(0, "LK-PARAMS", 35);
    BigDecimal a = CobolRuntime.readComp3(p, 0, 4, 7, 2, true);
    BigDecimal b = CobolRuntime.readComp3(p, 4, 4, 7, 2, true);

    CobolRuntime.writeComp3(p, 8, 4, 7, 2, true, a.add(b), false);
    BigDecimal quotient = CobolRuntime.decimalDivide(a, b);
    CobolRuntime.writeComp3(p, 8, 4, 7, 2, true, quotient, false);
    CobolRuntime.writeDisplayDecimal(p, 12, 6, 2, true, false, false, quotient, true);
    CobolRuntime.writeBinary(p, 18, 2, 4, 0, true, false, a.negate(), false);
    CobolRuntime.writeAlpha(p, 20, 5, CobolRuntime.readAlpha(p, 8, 4));

    int entryOffset = 25 + (3 - 1) * 2;
    CobolRuntime.writeDisplayDecimal(p, entryOffset, 2, 0, false, false, false, new BigDecimal("7"), false);
    BigDecimal entry = CobolRuntime.readDisplayDecimal(p, entryOffset, 2, 0, false, false, false);
    CobolRuntime.writeDisplayDecimal(p, entryOffset, 2, 0, false, false, false, entry.add(BigDecimal.ONE), false);
  }
}
"#;

#[test]
fn black_box_mode_hides_stage0_compiles_against_oracle_jar_and_catches_bugs() {
    let dir = temp_dir("black-box");
    let program = dir.join("NASTY.CBL");
    let out_dir = dir.join("out");
    fs::write(&program, NASTY_COBOL).unwrap();

    let normal_output = translate(&program, &out_dir);
    assert_success(&normal_output, "initial non-black-box translate failed");
    let normal_verify = verify_java(&out_dir, 1, false);
    assert_success(&normal_verify, "initial non-black-box verify failed");

    let output = translate_black_box(&program, &out_dir);
    assert_success(&output, "black-box translate NASTY failed");

    assert!(out_dir.join("oracle.jar").is_file());
    assert!(out_dir.join("layout.txt").is_file());
    for hidden in [
        "Stage0Program.java",
        "EquivalenceHarness.java",
        "manifest.json",
    ] {
        assert!(
            !out_dir.join(hidden).exists(),
            "{hidden} must not be present in black-box output"
        );
    }
    assert!(!out_dir.join(".oracle_build").exists());
    let layout = fs::read_to_string(out_dir.join("layout.txt")).unwrap();
    assert!(
        layout.len() < 2_500,
        "layout.txt is too large: {} bytes",
        layout.len()
    );
    assert!(layout.lines().count() < 80, "layout.txt is not compact");
    assert!(layout.contains("program=NASTY linkage=LK-PARAMS:35"));
    assert!(layout.contains("LK-RESULT-PACKED"));
    assert!(!layout.contains("DFHPF1"), "implicit CICS constants leaked");

    let contract = fs::read_to_string(out_dir.join("ProgramContract.java")).unwrap();
    assert!(contract.contains("public interface ProgramContract"));
    assert!(contract.contains("final class ProgramContext"));
    assert!(contract.contains("class HostEnv"));
    assert!(contract.contains("final class DiskHostEnv"));
    assert!(!contract.contains("final class Codec"));
    let stub = fs::read_to_string(out_dir.join("CandidateProgram.java")).unwrap();
    assert!(stub.contains("UnsupportedOperationException"));
    assert!(!stub.contains("Stage0Program"));

    let jar_listing = run({
        let mut command = Command::new(java_tool("jar"));
        command.arg("tf").arg(out_dir.join("oracle.jar"));
        command
    });
    assert_success(&jar_listing, "jar tf failed");
    let jar_listing = String::from_utf8_lossy(&jar_listing.stdout);
    assert!(jar_listing.contains("Stage0Program.class"));
    assert!(jar_listing.contains("EquivalenceHarness.class"));
    assert!(!jar_listing.contains("CandidateProgram.class"));

    let assert_concise = |output: &Output| {
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("verify-java status=mismatch run=") && stdout.contains(" seed=1"),
            "missing concise mismatch status\nstdout:\n{stdout}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains("initial-linkage="), "missing compact input");
        let lines = stdout.lines().collect::<Vec<_>>();
        assert!(
            lines.len() <= 6,
            "concise mismatch has {} lines:\n{stdout}",
            lines.len()
        );
        for line in lines {
            assert!(
                line.chars().count() <= 320,
                "concise mismatch line is too long ({} chars): {line}",
                line.chars().count()
            );
        }
    };

    let initial_stub = verify_java(&out_dir, 200, true);
    assert!(
        !initial_stub.status.success(),
        "unimplemented black-box stub unexpectedly passed"
    );
    assert_concise(&initial_stub);

    fs::write(out_dir.join("CandidateProgram.java"), NASTY_CANDIDATE).unwrap();
    let verified = verify_java(&out_dir, 200, true);
    assert_success(&verified, "correct candidate failed black-box verification");
    assert!(String::from_utf8_lossy(&verified.stdout).contains("verify-java status=ok runs=200"));

    let buggy = NASTY_CANDIDATE.replace(
        "CobolRuntime.writeComp3(p, 8, 4, 7, 2, true, quotient, false);",
        "CobolRuntime.writeComp3(p, 8, 4, 7, 2, true, quotient, true);",
    );
    assert_ne!(buggy, NASTY_CANDIDATE);
    fs::write(out_dir.join("CandidateProgram.java"), buggy).unwrap();
    let caught = verify_java(&out_dir, 200, true);
    assert!(!caught.status.success(), "black-box oracle missed a bug");
    assert_concise(&caught);

    fs::write(
        out_dir.join("CandidateProgram.java"),
        "public class CandidateProgram implements ProgramContract {\n  public void execute(ProgramContext ctx) { new Stage0Program().execute(ctx); }\n}\n",
    )
    .unwrap();
    let delegated = verify_java(&out_dir, 10, true);
    assert!(
        !delegated.status.success(),
        "delegating candidate was accepted in black-box mode"
    );
    assert!(
        String::from_utf8_lossy(&delegated.stderr).contains("trivial delegation is forbidden"),
        "missing standalone rejection\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&delegated.stdout),
        String::from_utf8_lossy(&delegated.stderr)
    );
}

#[test]
fn comp3_binary_rounding_redefines_and_candidate_negative_verification() {
    let dir = temp_dir("nasty");
    let program = dir.join("NASTY.CBL");
    let out_dir = dir.join("out");
    fs::write(&program, NASTY_COBOL).unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate NASTY failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("status=ok"),
        "unexpected translate output: {stdout}"
    );
    assert!(
        stdout.contains("unhandled=0"),
        "unexpected unhandled statements: {stdout}"
    );

    let manifest = fs::read_to_string(out_dir.join("manifest.json")).unwrap();
    let packed = manifest_object(&manifest, "LK-RESULT-PACKED OF LK-PARAMS");
    assert!(packed.contains("\"byte_offset\":8"), "{packed}");
    assert!(packed.contains("\"byte_length\":4"), "{packed}");
    assert!(packed.contains("\"usage\":\"COMP-3\""), "{packed}");
    let raw = manifest_object(&manifest, "LK-RESULT-RAW OF LK-PARAMS");
    assert!(raw.contains("\"byte_offset\":8"), "{raw}");
    assert!(raw.contains("\"redefines\":\"LK-RESULT-PACKED\""), "{raw}");
    let display = manifest_object(&manifest, "LK-RESULT-DISPLAY OF LK-PARAMS");
    assert!(display.contains("\"byte_offset\":12"), "{display}");
    assert!(display.contains("\"byte_length\":6"), "{display}");
    let binary = manifest_object(&manifest, "LK-RESULT-BINARY OF LK-PARAMS");
    assert!(binary.contains("\"byte_offset\":18"), "{binary}");
    assert!(binary.contains("\"byte_length\":2"), "{binary}");
    let entry = manifest_object(&manifest, "LK-ENTRY OF LK-TABLE OF LK-PARAMS");
    assert!(entry.contains("\"occurs\":5"), "{entry}");
    assert!(entry.contains("\"stride\":2"), "{entry}");
    assert!(
        manifest.contains("\"unhandled_statements\":[]"),
        "manifest had unhandled statements"
    );
    assert!(
        !manifest.contains("\"translate_us\":0"),
        "translation time was not populated"
    );

    fs::write(out_dir.join("CandidateProgram.java"), NASTY_CANDIDATE).unwrap();
    let verified = verify_java(&out_dir, 2000, true);
    assert_success(
        &verified,
        "correct standalone candidate failed verification",
    );
    assert!(String::from_utf8_lossy(&verified.stdout).contains("verify-java status=ok runs=2000"));

    let driver = r#"import java.math.BigDecimal;
public class NastyDriver {
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    byte[] p = new byte[35];
    ctx.linkage.put("LK-PARAMS", p);
    CobolRuntime.writeComp3(p, 0, 4, 7, 2, true, new BigDecimal("20.00"), false);
    CobolRuntime.writeComp3(p, 4, 4, 7, 2, true, new BigDecimal("3.00"), false);
    for (int i = 25; i < 35; i++) p[i] = (byte) '0';
    new Stage0Program().execute(ctx);
    System.out.println(CobolRuntime.hex(p));
  }
}
"#;
    let exact = compile_and_run_driver(&dir, &out_dir, "NastyDriver", driver);
    assert_eq!(
        exact.trim(),
        "0002000c0000300c0000666c303030363637ffec0000666c2030303030303830303030",
        "exact COMP-3/display/binary/redefines bytes differed"
    );

    let buggy = NASTY_CANDIDATE.replace(
        "CobolRuntime.writeComp3(p, 8, 4, 7, 2, true, quotient, false);",
        "CobolRuntime.writeComp3(p, 8, 4, 7, 2, true, quotient, true);",
    );
    assert_ne!(buggy, NASTY_CANDIDATE);
    fs::write(out_dir.join("CandidateProgram.java"), buggy).unwrap();
    let caught = verify_java(&out_dir, 2000, true);
    assert!(
        !caught.status.success(),
        "ROUNDED candidate bug was not caught"
    );
    assert!(
        String::from_utf8_lossy(&caught.stdout).contains("verify-java status=mismatch"),
        "missing counterexample output\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&caught.stdout),
        String::from_utf8_lossy(&caught.stderr)
    );

    fs::write(
        out_dir.join("CandidateProgram.java"),
        "public class CandidateProgram implements ProgramContract {\n  public void execute(ProgramContext ctx) { new Stage0Program().execute(ctx); }\n}\n",
    )
    .unwrap();
    let delegated = verify_java(&out_dir, 10, true);
    assert!(
        !delegated.status.success(),
        "delegating candidate was accepted"
    );
    assert!(
        String::from_utf8_lossy(&delegated.stderr).contains("trivial delegation is forbidden"),
        "missing standalone rejection\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&delegated.stdout),
        String::from_utf8_lossy(&delegated.stderr)
    );
}

const CONTROL_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. CONTROL.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT INFILE ASSIGN TO "INFILE".
           SELECT OUTFILE ASSIGN TO "OUTFILE".
       DATA DIVISION.
       FILE SECTION.
       FD  INFILE.
       01  INREC PIC X(4).
       FD  OUTFILE.
       01  OUTREC PIC X(8).
       WORKING-STORAGE SECTION.
       01  WS-I PIC 9(2) VALUE 0.
       01  WS-COUNT PIC 9(2) VALUE 0.
       01  WS-SEL PIC 9 VALUE 0.
       01  WS-INIT PIC X VALUE SPACE.
       01  WS-DEP PIC X VALUE SPACE.
       01  WS-EOF PIC X VALUE "N".
       01  WS-TEXT PIC X(8).
       LINKAGE SECTION.
       01  LK-CODE PIC X(2).
       01  LK-OUT PIC X(20).
       PROCEDURE DIVISION USING LK-CODE LK-OUT.
       MAIN.
           PERFORM INIT-PARA THRU INIT-END
           PERFORM VARYING WS-I FROM 1 BY 1 UNTIL WS-I > 3
             ADD 1 TO WS-COUNT
           END-PERFORM
           EVALUATE LK-CODE
             WHEN "01" MOVE "ONE" TO LK-OUT
             WHEN "02" MOVE "TWO" TO LK-OUT
             WHEN OTHER MOVE "OTHER" TO LK-OUT
           END-EVALUATE
           DISPLAY WS-INIT
           MOVE 2 TO WS-SEL
           GO TO DEPEND-A DEPEND-B DEPENDING ON WS-SEL.
       DEPEND-A.
           MOVE "A" TO WS-DEP
           GO TO DEPEND-END.
       DEPEND-B.
           MOVE "B" TO WS-DEP.
       DEPEND-END.
           IF WS-DEP = "B" THEN
             MOVE "B" TO WS-TEXT
           END-IF
           IF WS-COUNT = 3 THEN
             OPEN INPUT INFILE
             READ INFILE AT END MOVE "EOF" TO WS-TEXT END-READ
             CLOSE INFILE
             OPEN OUTPUT OUTFILE
             MOVE WS-TEXT TO OUTREC
             WRITE OUTREC
             CLOSE OUTFILE
             CALL "SUBPROG" USING LK-OUT
             DISPLAY LK-OUT
           ELSE
             GO TO DONE-PARA
           END-IF
           GO TO DONE-PARA.
       INIT-PARA.
           MOVE SPACES TO WS-TEXT.
       INIT-END.
           MOVE "I" TO WS-INIT
           EXIT.
       DONE-PARA.
           GOBACK.
"#;

const CONTROL_CANDIDATE: &str = r#"public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    byte[] code = ctx.arg(0, "LK-CODE", 2);
    byte[] out = ctx.arg(1, "LK-OUT", 20);

    byte[] wsText = new byte[8];
    CobolRuntime.writeAlpha(wsText, 0, 8, "");
    ctx.env.display("I");
    CobolRuntime.writeAlpha(wsText, 0, 8, "B");
    int count = 0;
    for (int i = 1; i <= 3; i++) count++;

    if (CobolRuntime.compareAlpha(CobolRuntime.readAlpha(code, 0, 2), "01") == 0) {
      CobolRuntime.writeAlpha(out, 0, 20, "ONE");
    } else if (CobolRuntime.compareAlpha(CobolRuntime.readAlpha(code, 0, 2), "02") == 0) {
      CobolRuntime.writeAlpha(out, 0, 20, "TWO");
    } else {
      CobolRuntime.writeAlpha(out, 0, 20, "OTHER");
    }

    if (count == 3) {
      ctx.env.openFile("INFILE", "INPUT");
      byte[] inrec = new byte[4];
      boolean eof = ctx.env.readFile("INFILE", inrec);
      if (eof) CobolRuntime.writeAlpha(wsText, 0, 8, "EOF");
      ctx.env.closeFile("INFILE");
      ctx.env.openFile("OUTFILE", "OUTPUT");
      byte[] outrec = new byte[8];
      CobolRuntime.writeAlpha(outrec, 0, 8, CobolRuntime.readAlpha(wsText, 0, 8));
      ctx.env.writeFile("OUTFILE", outrec);
      ctx.env.closeFile("OUTFILE");
      byte[] callArg = CobolRuntime.copyRegion(out, 0, 20);
      ctx.env.call("SUBPROG", new byte[][]{callArg});
      CobolRuntime.copyBytesPadded(callArg, 0, out, 0, 20);
      ctx.env.display(CobolRuntime.readAlpha(out, 0, 20));
    }
  }
}
"#;

#[test]
fn perform_evaluate_file_call_trace_and_standalone_candidate() {
    let dir = temp_dir("control");
    let program = dir.join("CONTROL.CBL");
    let out_dir = dir.join("out");
    fs::write(&program, CONTROL_COBOL).unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate CONTROL failed");
    assert!(String::from_utf8_lossy(&output.stdout).contains("unhandled=0"));
    fs::write(out_dir.join("CandidateProgram.java"), CONTROL_CANDIDATE).unwrap();
    let verified = verify_java(&out_dir, 500, true);
    assert_success(
        &verified,
        "standalone CONTROL candidate failed verification",
    );
    assert!(String::from_utf8_lossy(&verified.stdout).contains("verify-java status=ok runs=500"));

    let driver = r#"public class ControlDriver {
  private static String esc(String value) {
    StringBuilder out = new StringBuilder();
    for (int i = 0; i < value.length(); i++) {
      char ch = value.charAt(i);
      if (ch == '\\') out.append("\\\\");
      else if (ch == '"') out.append("\\\"");
      else if (ch < 32 || ch > 126) out.append(String.format("\\u%04x", (int) ch));
      else out.append(ch);
    }
    return out.toString();
  }
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    ctx.env = new HostEnv(1L);
    byte[] code = new byte[2];
    byte[] out = new byte[20];
    CobolRuntime.writeAlpha(code, 0, 2, "01");
    CobolRuntime.writeAlpha(out, 0, 20, "");
    ctx.linkage.put("LK-CODE", code);
    ctx.linkage.put("LK-OUT", out);
    new Stage0Program().execute(ctx);
    System.out.println("LINKAGE:" + CobolRuntime.hex(out));
    for (String event : ctx.env.trace) System.out.println("TRACE:" + esc(event));
  }
}
"#;
    let exact = compile_and_run_driver(&dir, &out_dir, "ControlDriver", driver);
    let expected = concat!(
        "LINKAGE:4e4e472021201f22202020202020202020202020\n",
        "TRACE:DISPLAY:I\n",
        "TRACE:OPEN:INFILE:INPUT\n",
        "TRACE:READ:INFILE:302e552e\n",
        "TRACE:CLOSE:INFILE\n",
        "TRACE:OPEN:OUTFILE:OUTPUT\n",
        "TRACE:WRITE:OUTFILE:4220202020202020\n",
        "TRACE:CLOSE:OUTFILE\n",
        "TRACE:CALL:SUBPROG:4f4e452020202020202020202020202020202020\n",
        "TRACE:DISPLAY:NNG ! \\u001f\\\"            \n"
    );
    assert_eq!(exact, expected, "concrete host trace differed");
}

const CICS_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. CICSTEST.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-UNUSED PIC X.
       LINKAGE SECTION.
       01  DFHCOMMAREA.
           05  CA-TRAN PIC X(4).
           05  CA-OUT PIC X(10).
       PROCEDURE DIVISION.
       MAIN.
           IF CA-TRAN = "ABCD" THEN
             MOVE "OK" TO CA-OUT
             EXEC CICS RETURN END-EXEC
           ELSE
             MOVE "BAD" TO CA-OUT
             EXEC CICS XCTL PROGRAM("NEXTPGM") COMMAREA(DFHCOMMAREA)
               LENGTH(14)
             END-EXEC
           END-IF
           GOBACK.
"#;

const CICS_CANDIDATE: &str = r#"public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    byte[] commarea = ctx.arg(0, "DFHCOMMAREA", 14);
    if (CobolRuntime.compareAlpha(CobolRuntime.readAlpha(commarea, 0, 4), "ABCD") == 0) {
      CobolRuntime.writeAlpha(commarea, 4, 10, "OK");
      ctx.env.cics("RETURN", "RETURN END-EXEC");
    } else {
      CobolRuntime.writeAlpha(commarea, 4, 10, "BAD");
      byte[] payload = CobolRuntime.copyRegion(commarea, 0, 14);
      ctx.env.cicsCommarea("XCTL", "NEXTPGM", payload);
    }
  }
}
"#;

#[test]
fn cics_commarea_xctl_and_return_compile_and_verify() {
    let dir = temp_dir("cics");
    let program = dir.join("CICSTEST.CBL");
    let out_dir = dir.join("out");
    fs::write(&program, CICS_COBOL).unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate CICS failed");
    assert!(String::from_utf8_lossy(&output.stdout).contains("unhandled=0"));
    let manifest = fs::read_to_string(out_dir.join("manifest.json")).unwrap();
    assert!(
        manifest.contains("\"cics_commands\":[\"RETURN\",\"XCTL\"]"),
        "{manifest}"
    );

    fs::write(out_dir.join("CandidateProgram.java"), CICS_CANDIDATE).unwrap();
    let verified = verify_java(&out_dir, 500, true);
    assert_success(&verified, "standalone CICS candidate failed verification");
    assert!(String::from_utf8_lossy(&verified.stdout).contains("verify-java status=ok runs=500"));

    let driver = r#"public class CicsDriver {
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    ctx.env = new HostEnv(1L);
    byte[] ca = new byte[14];
    CobolRuntime.writeAlpha(ca, 0, 14, "");
    CobolRuntime.writeAlpha(ca, 0, 4, "WXYZ");
    ctx.linkage.put("DFHCOMMAREA", ca);
    new Stage0Program().execute(ctx);
    System.out.println("LINKAGE:" + CobolRuntime.hex(ca));
    for (String event : ctx.env.trace) System.out.println("TRACE:" + event);
  }
}
"#;
    let exact = compile_and_run_driver(&dir, &out_dir, "CicsDriver", driver);
    assert_eq!(
        exact,
        concat!(
            "LINKAGE:5758595a42414420202020202020\n",
            "TRACE:CICS:XCTL:NEXTPGM:5758595a42414420202020202020\n"
        ),
        "concrete CICS commarea/trace differed"
    );
}

#[test]
fn decimal_refmod_deterministic_date_exec_include_builtins_and_alter() {
    let dir = temp_dir("regression-mainframe-shapes");
    let program = dir.join("REGMAIN.CBL");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. REGMAIN.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       EXEC SQL INCLUDE SQLCA END-EXEC.
       01  WS-FIELDS.
           05  WS-DATE-TIME PIC X(21).
           05  WS-AMT PIC 9(5)V99 VALUE 2525.00.
           05  WS-NEG PIC S9(5)V99 VALUE -1025.00.
           05  WS-DISPLAY PIC X(30).
           05  WS-SQLCODE PIC S9(9) COMP.
       LINKAGE SECTION.
       01  DFHCOMMAREA PIC X(20).
       PROCEDURE DIVISION USING DFHCOMMAREA.
       MAIN.
           EXEC SQL SELECT VALUE1 FROM OWNER.TABLE1 END-EXEC
           MOVE SQLCODE TO WS-SQLCODE
           MOVE FUNCTION CURRENT-DATE(1:4) TO WS-DISPLAY
           ACCEPT WS-DATE-TIME FROM DATE YYYYMMDD
           MOVE WS-DATE-TIME(12:08) TO WS-DISPLAY
           MOVE 2525.00 TO WS-AMT
           MOVE -1025.00 TO WS-NEG
           IF EIBAID = DFHENTER
              ALTER ALTERED-PARA TO PROCEED TO END-PARA
           END-IF
           GO TO ALTERED-PARA.
       ALTERED-PARA.
           GO TO END-PARA.
       END-PARA.
           ENTRY "REGENTRY" USING DFHCOMMAREA
           GOBACK.
"#,
    )
    .unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate regression program failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("unhandled=0"),
        "unexpected output: {stdout}"
    );

    let stage0 = fs::read_to_string(out_dir.join("Stage0Program.java")).unwrap();
    let contract = fs::read_to_string(out_dir.join("ProgramContract.java")).unwrap();
    let runtime = fs::read_to_string(out_dir.join("CobolRuntime.java")).unwrap();
    assert!(
        stage0.contains("new java.math.BigDecimal(\"2525.00\")"),
        "decimal literal was split or lost"
    );
    assert!(
        stage0.contains("new java.math.BigDecimal(\"-1025.00\")"),
        "signed decimal literal was split or lost"
    );
    assert!(
        !stage0.contains("LocalDateTime"),
        "wall-clock CURRENT-DATE remains in Stage0"
    );
    assert!(
        !runtime.contains("LocalDateTime"),
        "wall-clock CURRENT-DATE remains in runtime"
    );
    assert!(contract.contains("mix(seed"), "date is not seed-derived");
    assert!(
        stage0.contains("st.ctx.env.currentDate()"),
        "CURRENT-DATE does not use HostEnv"
    );
    assert!(
        stage0.contains("initHostRegisters(st);"),
        "host registers are not initialized"
    );
    assert!(
        stage0.contains("st.ctx.env.sql("),
        "EXEC SQL did not reach HostEnv"
    );
    assert!(
        stage0.contains("alterTargets"),
        "ALTER dispatch support missing"
    );
    assert!(
        !stage0.contains("= 08;"),
        "leading-zero integer literal survived"
    );

    let verified = verify_java(&out_dir, 20, false);
    assert_success(&verified, "regression program failed verify-java");
}

#[test]
fn cobol_semantics_entry_odo_file_status_hex_and_verbose_conditions() {
    let dir = temp_dir("semantic-five-fixes");
    let program = dir.join("SEMFIX.CBL");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. SEMFIX.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT INFILE ASSIGN TO "INFILE"
                  FILE STATUS IS WS-FILE-STATUS.
       DATA DIVISION.
       FILE SECTION.
       FD  INFILE.
       01  INREC PIC X(4).
       WORKING-STORAGE SECTION.
       01  WS-FILE-STATUS PIC X(2).
       01  WS-ODO.
           05  WS-LEN PIC 9(2) VALUE 10.
           05  WS-TEXT.
               10  WS-CHAR PIC X OCCURS 0 TO 10 TIMES
                   DEPENDING ON WS-LEN.
       01  WS-CODE PIC X(2) VALUE X'0003'.
           88  CODE-IS-HEX VALUE X'0003'.
       01  WS-A PIC 9(2) VALUE 1.
       01  WS-B PIC 9(2) VALUE 2.
       01  WS-Z PIC 9 VALUE 0.
       01  WS-P PIC 9 VALUE 1.
       01  WS-FLAGS PIC X(10) VALUE SPACES.
       LINKAGE SECTION.
       01  LK-OUT.
           05  LK-FLAGS PIC X(10).
           05  LK-ODO PIC X(10).
           05  LK-HEX PIC X(2).
       PROCEDURE DIVISION USING LK-OUT.
           MOVE SPACES TO WS-FLAGS
           MOVE 'abcdefghijklmnopqrst' TO WS-TEXT
           MOVE WS-TEXT TO LK-ODO
           OPEN INPUT INFILE
           IF WS-FILE-STATUS = '00'
             MOVE 'O' TO WS-FLAGS(1:1)
           END-IF
           READ INFILE
           IF WS-FILE-STATUS = '00'
             MOVE 'R' TO WS-FLAGS(2:1)
           ELSE
             IF WS-FILE-STATUS = '10'
               MOVE 'E' TO WS-FLAGS(2:1)
             END-IF
           END-IF
           CLOSE INFILE
           IF WS-FILE-STATUS = '00'
             MOVE 'C' TO WS-FLAGS(3:1)
           END-IF
           IF CODE-IS-HEX
             MOVE 'H' TO WS-FLAGS(4:1)
           END-IF
           MOVE X'0003' TO LK-HEX
           IF LK-HEX = X'0003'
             MOVE 'X' TO WS-FLAGS(5:1)
           END-IF
           IF WS-A IS LESS THAN WS-B
             MOVE 'L' TO WS-FLAGS(6:1)
           END-IF
           IF WS-A NOT EQUAL TO WS-B
             MOVE 'N' TO WS-FLAGS(7:1)
           END-IF
           IF WS-Z IS ZERO
             MOVE 'Z' TO WS-FLAGS(8:1)
           END-IF
           IF WS-P IS POSITIVE
             MOVE 'P' TO WS-FLAGS(9:1)
           END-IF
           MOVE WS-FLAGS TO LK-FLAGS.
       TAIL-PARA.
           MOVE 'T' TO LK-FLAGS(10:1)
           GOBACK.
"#,
    )
    .unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate semantic regression program failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("unhandled=0"),
        "unexpected output: {stdout}"
    );

    let stage0 = fs::read_to_string(out_dir.join("Stage0Program.java")).unwrap();
    assert!(
        stage0.contains("paragraph <entry>"),
        "anonymous PROCEDURE DIVISION entry block missing"
    );
    assert!(
        stage0.contains("CobolRuntime.bytesFromHex(\"0003\")"),
        "hex literal did not compile to raw bytes"
    );
    assert!(
        stage0.contains("java.util.Arrays.equals"),
        "level-88 hex condition is not a raw byte comparison"
    );
    assert!(
        stage0.contains("(readEof1 ? \"10\" : \"00\")"),
        "READ did not update FILE STATUS"
    );
    assert!(
        stage0.contains("CobolRuntime.cmp(")
            && stage0.contains(", CobolRuntime.readDisplayDecimal(")
            && stage0.contains(") < 0"),
        "verbose LESS THAN comparison missing"
    );
    assert!(
        stage0.contains("signum() == 0") && stage0.contains("signum() > 0"),
        "verbose sign conditions missing"
    );
    assert!(
        !stage0.contains("readAlpha(st.missing"),
        "figurative constant MOVE resolved to missing storage"
    );

    let manifest = fs::read_to_string(out_dir.join("manifest.json")).unwrap();
    let table_start = manifest
        .find("\"name\":\"WS-CHAR OF WS-TEXT OF WS-ODO\"")
        .expect("ODO table missing");
    let table_end = manifest[table_start..]
        .find('}')
        .map(|offset| table_start + offset + 1)
        .unwrap();
    let table = &manifest[table_start..table_end];
    assert!(
        table.contains("\"byte_length\":10"),
        "ODO buffer length incorrect: {table}"
    );
    assert!(
        table.contains("\"occurs\":10"),
        "OCCURS did not allocate maximum: {table}"
    );
    assert!(
        table.contains("\"depending_on\":\"WS-LEN\""),
        "ODO DEPENDING ON operand missing: {table}"
    );
    assert!(
        manifest.contains("\"file_status\":\"WS-FILE-STATUS\""),
        "FILE STATUS was not recorded for SELECT"
    );

    let verified = verify_java(&out_dir, 10, false);
    assert_success(&verified, "semantic regression program failed verify-java");

    let driver = r#"public class SemanticsDriver {
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    ctx.env = new HostEnv(1L) {
      @Override public boolean readFile(String file, byte[] recordOut) {
        CobolRuntime.writeAlpha(recordOut, 0, recordOut.length, "DATA");
        trace.add("READ:" + file + ":CONTROLLED");
        return false;
      }
    };
    byte[] out = ctx.arg(0, "LK-OUT", 22);
    new Stage0Program().execute(ctx);
    System.out.println("HEX:" + CobolRuntime.hex(out));
    System.out.println("FLAGS:" + CobolRuntime.readAlpha(out, 0, 10));
    System.out.println("ODO:" + CobolRuntime.readAlpha(out, 10, 10));
  }
}
"#;
    let exact = compile_and_run_driver(&dir, &out_dir, "SemanticsDriver", driver);
    assert_eq!(
        exact,
        concat!(
            "HEX:4f524348584c4e5a50546162636465666768696a0003\n",
            "FLAGS:ORCHXLNZPT\n",
            "ODO:abcdefghij\n"
        ),
        "concrete semantic runtime output differed"
    );
}

#[test]
fn call_using_odo_group_uses_dynamic_runtime_length() {
    let dir = temp_dir("dynamic-odo-call");
    let program = dir.join("ODODYN.CBL");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. ODODYN.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-ODO.
           05  WS-LEN PIC 9(2) VALUE 03.
           05  WS-TEXT.
               10  WS-CHAR PIC X OCCURS 0 TO 10 TIMES
                   DEPENDING ON WS-LEN.
       PROCEDURE DIVISION.
           MOVE 'ABCDEFGHIJ' TO WS-TEXT
           CALL 'SUBPROG' USING WS-ODO
           GOBACK.
"#,
    )
    .unwrap();
    let output = translate(&program, &out_dir);
    assert_success(&output, "translate dynamic ODO program failed");
    let stage0 = fs::read_to_string(out_dir.join("Stage0Program.java")).unwrap();
    assert!(
        stage0.contains("Math.max(0, Math.min(10"),
        "dynamic OCCURS length expression missing"
    );
    let manifest = fs::read_to_string(out_dir.join("manifest.json")).unwrap();
    assert!(
        manifest.contains("\"min_occurs\":0"),
        "minimum OCCURS bound missing from manifest"
    );

    let verified = verify_java(&out_dir, 5, false);
    assert_success(&verified, "dynamic ODO program failed verify-java");

    let driver = r#"public class OdoDriver {
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    ctx.env = new HostEnv(1L);
    new Stage0Program().execute(ctx);
    for (String event : ctx.env.trace) System.out.println("TRACE:" + event);
  }
}
"#;
    let exact = compile_and_run_driver(&dir, &out_dir, "OdoDriver", driver);
    assert_eq!(exact, "TRACE:CALL:SUBPROG:3033414243\n");
}

fn cobc_tool() -> Option<PathBuf> {
    let bundled = PathBuf::from("/tmp/legible-cobc-env/bin/cobc");
    if bundled.exists() {
        return Some(bundled);
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join("cobc"))
            .find(|candidate| candidate.is_file())
    })
}

fn billing_record(
    kind: char,
    account: &str,
    qty_cents: u32,
    rate_cents: u32,
    adj_cents: i32,
    code: char,
) -> String {
    let mut acct = account.chars().take(8).collect::<String>();
    while acct.len() < 8 {
        acct.push(' ');
    }
    let sign = if adj_cents < 0 { '-' } else { '+' };
    format!(
        "{kind}{acct}{qty_cents:05}{rate_cents:04}{sign}{:05}{code}",
        adj_cents.abs()
    )
}

const BATCH_BILLING_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. BILLING.
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT IN-FILE ASSIGN TO "input.dat"
               ORGANIZATION IS LINE SEQUENTIAL
               FILE STATUS IS WS-IN-STATUS.
           SELECT OUT-FILE ASSIGN TO "output.dat"
               ORGANIZATION IS LINE SEQUENTIAL
               FILE STATUS IS WS-OUT-STATUS.
       DATA DIVISION.
       FILE SECTION.
       FD  IN-FILE.
       01  IN-REC.
           05  IN-TYPE                PIC X.
               88  TYPE-STANDARD      VALUE "A".
               88  TYPE-ADJUSTMENT    VALUE "B".
           05  IN-ACCOUNT             PIC X(8).
           05  IN-QTY                 PIC 9(3)V99.
           05  IN-RATE                PIC 9(2)V99.
           05  IN-ADJUSTMENT          PIC S9(3)V99
               SIGN IS LEADING SEPARATE.
           05  IN-CODE                PIC X.
               88  PREMIUM-CODE       VALUE "P".
               88  EXEMPT-CODE        VALUE "E".
           05  FILLER                 PIC X(39).
       FD  OUT-FILE.
       01  OUT-REC.
           05  OUT-ACCOUNT            PIC X(8).
           05  OUT-CLASS              PIC X.
           05  OUT-BASE               PIC 9(7)V99.
           05  OUT-TAX                PIC 9(5)V99.
           05  OUT-NET                PIC S9(7)V99
               SIGN IS LEADING SEPARATE.
           05  OUT-FLAG               PIC X.
           05  OUT-BODY               PIC X(40).
       WORKING-STORAGE SECTION.
       01  WS-IN-STATUS               PIC X(2).
       01  WS-OUT-STATUS              PIC X(2).
       01  WS-EOF-FLAG                PIC X VALUE "N".
           88  END-OF-FILE            VALUE "Y".
       01  WS-QTY-PACKED              PIC S9(5)V99 COMP-3.
       01  WS-RATE-PACKED             PIC S9(4)V99 COMP-3.
       01  WS-ADJ-PACKED              PIC S9(5)V99 COMP-3.
       01  WS-BASE                    PIC S9(7)V99 COMP-3.
       01  WS-TAX                     PIC S9(7)V99 COMP-3.
       01  WS-GROSS                   PIC S9(8)V99 COMP-3.
       01  WS-NET                     PIC S9(8)V99 COMP-3.
       01  WS-UNROUNDED               PIC S9(7)V99 COMP-3.
       01  WS-ROUNDED                 PIC S9(7)V99 COMP-3.
       01  WS-FEE                     PIC S9(7)V99 COMP-3.
       01  WS-ROUND-DELTA             PIC S9(7)V99 COMP-3.
       01  WS-TOTAL-NET               PIC S9(9)V99 COMP-3.
       01  WS-TOTAL-RAW REDEFINES WS-TOTAL-NET
                                      PIC X(6).
       01  WS-AVERAGE                 PIC S9(7)V99 COMP-3.
       01  WS-COUNT                   PIC 9(5) VALUE ZERO.
       01  WS-IDX                     PIC 9 VALUE 1.
       01  WS-RATE-TABLE.
           05  WS-RATE-ENTRY          PIC S9(4)V99 COMP-3
               OCCURS 3 TIMES.
       01  WS-CLASS                   PIC X VALUE SPACE.
       01  WS-FLAG                    PIC X VALUE SPACE.
       01  WS-DISPLAY-COUNT           PIC 9(5).
       PROCEDURE DIVISION.
       MAIN-CONTROL.
           PERFORM INIT-PROGRAM THRU INIT-EXIT
           OPEN INPUT IN-FILE
           OPEN OUTPUT OUT-FILE
           PERFORM UNTIL END-OF-FILE
             READ IN-FILE
               AT END
                 MOVE "Y" TO WS-EOF-FLAG
               NOT AT END
                 PERFORM PROCESS-RECORD THRU PROCESS-EXIT
             END-READ
           END-PERFORM
           PERFORM FINALIZE-PROGRAM THRU FINAL-EXIT
           STOP RUN.
       INIT-PROGRAM.
           MOVE ZERO TO WS-TOTAL-NET
           MOVE ZERO TO WS-COUNT
           MOVE "N" TO WS-EOF-FLAG
           MOVE 1 TO WS-IDX.
       INIT-SECOND.
           MOVE SPACES TO OUT-REC.
       INIT-EXIT.
           CONTINUE.
       PROCESS-RECORD.
           MOVE IN-QTY TO WS-QTY-PACKED
           MOVE IN-RATE TO WS-RATE-PACKED
           MOVE IN-ADJUSTMENT TO WS-ADJ-PACKED
           PERFORM VARYING WS-IDX FROM 1 BY 1 UNTIL WS-IDX > 3
             MOVE WS-RATE-PACKED TO WS-RATE-ENTRY(WS-IDX)
           END-PERFORM
           MOVE WS-RATE-ENTRY(3) TO WS-RATE-PACKED
           COMPUTE WS-BASE = WS-QTY-PACKED * WS-RATE-PACKED
           ADD WS-ADJ-PACKED TO WS-BASE
           EVALUATE IN-TYPE
             WHEN "A"
               COMPUTE WS-TAX ROUNDED = WS-BASE * 0.075
               MOVE "S" TO WS-CLASS
             WHEN "B"
               COMPUTE WS-TAX = WS-BASE * 0.025
               MOVE "J" TO WS-CLASS
             WHEN OTHER
               MOVE ZERO TO WS-TAX
               MOVE "X" TO WS-CLASS
           END-EVALUATE
           IF PREMIUM-CODE
             MULTIPLY WS-BASE BY 0.015 GIVING WS-FEE ROUNDED
             MOVE "P" TO WS-FLAG
           ELSE
             IF EXEMPT-CODE
               MOVE ZERO TO WS-FEE
               MOVE "E" TO WS-FLAG
             ELSE
               MULTIPLY WS-BASE BY 0.005 GIVING WS-FEE
               MOVE "N" TO WS-FLAG
             END-IF
           END-IF
           ADD WS-BASE WS-TAX GIVING WS-GROSS
           SUBTRACT WS-FEE FROM WS-GROSS GIVING WS-NET
           DIVIDE WS-BASE BY 8 GIVING WS-UNROUNDED
           DIVIDE WS-BASE BY 8 GIVING WS-ROUNDED ROUNDED
           SUBTRACT WS-UNROUNDED FROM WS-ROUNDED GIVING WS-ROUND-DELTA
           ADD WS-ROUND-DELTA TO WS-FEE
           ADD WS-NET TO WS-TOTAL-NET
           ADD 1 TO WS-COUNT
           PERFORM WRITE-RECORD THRU WRITE-EXIT.
       PROCESS-EXIT.
           CONTINUE.
       WRITE-RECORD.
           MOVE SPACES TO OUT-REC
           MOVE IN-ACCOUNT TO OUT-ACCOUNT
           MOVE WS-CLASS TO OUT-CLASS
           MOVE WS-BASE TO OUT-BASE
           MOVE WS-TAX TO OUT-TAX
           MOVE WS-NET TO OUT-NET
           MOVE WS-FLAG TO OUT-FLAG
           STRING IN-ACCOUNT IN-TYPE OUT-BASE OUT-TAX
             INTO OUT-BODY
           WRITE OUT-REC.
       WRITE-EXIT.
           CONTINUE.
       FINALIZE-PROGRAM.
           MOVE WS-COUNT TO WS-DISPLAY-COUNT
           IF WS-COUNT > ZERO
             COMPUTE WS-AVERAGE ROUNDED = WS-TOTAL-NET / WS-COUNT
           ELSE
             MOVE ZERO TO WS-AVERAGE
             MOVE 4 TO RETURN-CODE
           END-IF
           DISPLAY "COUNT=" WS-DISPLAY-COUNT "|"
           DISPLAY "NET=" WS-TOTAL-NET "|"
           DISPLAY "AVG=" WS-AVERAGE "|"
           CLOSE IN-FILE
           CLOSE OUT-FILE.
       FINAL-EXIT.
           CONTINUE.
"#;

#[test]
fn stage0_matches_gnucobol_cobc_bit_for_bit_on_batch_transactions() {
    let Some(cobc) = cobc_tool() else {
        eprintln!("skipping cobc differential test: cobc not installed");
        return;
    };
    if Path::new("/tmp/legible-cobc-env/bin/cobc").exists() {
        assert_eq!(cobc, PathBuf::from("/tmp/legible-cobc-env/bin/cobc"));
    }

    let dir = temp_dir("cobc-differential");
    let program = dir.join("billing.cbl");
    fs::write(&program, BATCH_BILLING_COBOL).unwrap();
    let native = dir.join("billing-native");
    let compile = run({
        let mut command = Command::new(&cobc);
        command.arg("-x").arg(&program).arg("-o").arg(&native);
        command
    });
    assert_success(&compile, "cobc native compile failed");

    let out_dir = dir.join("out");
    let translated = translate(&program, &out_dir);
    assert_success(&translated, "translate billing program failed");
    assert!(String::from_utf8_lossy(&translated.stdout).contains("unhandled=0"));
    let verified = verify_java(&out_dir, 5, false);
    assert_success(
        &verified,
        "generated billing Java failed compile/fuzz smoke test",
    );

    let mut cases: Vec<(String, Vec<String>, bool, bool)> = Vec::new();
    cases.push(("empty".into(), vec![], false, true));
    cases.push((
        "positive".into(),
        vec![billing_record('A', "ACCT0001", 1234, 250, 123, 'P')],
        false,
        true,
    ));
    cases.push((
        "negative-adjustment".into(),
        vec![billing_record('B', "ACCT0002", 1000, 1250, -5000, 'N')],
        false,
        true,
    ));
    cases.push((
        "zero".into(),
        vec![billing_record('A', "ACCT0003", 0, 0, 0, 'E')],
        false,
        true,
    ));
    cases.push((
        "round-half".into(),
        vec![billing_record('A', "ACCT0004", 1, 100, 0, 'N')],
        false,
        true,
    ));
    cases.push((
        "round-boundary".into(),
        vec![billing_record('B', "ACCT0005", 125, 100, 1, 'N')],
        false,
        true,
    ));
    cases.push((
        "negative-net".into(),
        vec![billing_record('B', "ACCT0006", 100, 100, -99999, 'P')],
        false,
        true,
    ));
    cases.push((
        "other-type".into(),
        vec![billing_record('C', "ACCT0007", 99999, 9999, 12345, 'P')],
        false,
        true,
    ));
    cases.push((
        "crlf".into(),
        vec![billing_record('A', "CRLF0001", 222, 333, -11, 'E')],
        true,
        true,
    ));
    cases.push(("shortline".into(), vec!["ASHRT1".into()], false, true));
    let mut exact_width = billing_record('A', "WIDE0001", 222, 333, -11, 'E');
    while exact_width.len() < 64 {
        exact_width.push('X');
    }
    cases.push(("exact-width".into(), vec![exact_width], false, true));
    cases.push((
        "multi3".into(),
        vec![
            billing_record('A', "M0000001", 1234, 250, 123, 'P'),
            billing_record('B', "M0000002", 1, 100, 0, 'N'),
            billing_record('C', "M0000003", 0, 9999, -1, 'E'),
        ],
        false,
        true,
    ));
    for n in 0..13u32 {
        let mut rows = Vec::new();
        for j in 0..(1 + n % 5) {
            let kind = ['A', 'B', 'C'][((n + j) % 3) as usize];
            let code = ['P', 'E', 'N'][((n + 2 * j) % 3) as usize];
            rows.push(billing_record(
                kind,
                &format!("N{n:02}{j:02}X"),
                (n * 733 + j * 197) % 100000,
                (n * 37 + j * 113) % 10000,
                ((n * 991 + j * 313) % 199999) as i32 - 99999,
                code,
            ));
        }
        cases.push((format!("generated-{n}"), rows, n % 2 == 0, n % 3 != 0));
    }
    assert_eq!(cases.len(), 25);

    let classes = out_dir.join("classes");
    for (index, (name, rows, crlf, final_newline)) in cases.iter().enumerate() {
        let case_dir = dir.join("cases").join(format!("{index:02}-{name}"));
        fs::create_dir_all(&case_dir).unwrap();
        let newline = if *crlf { "\r\n" } else { "\n" };
        let mut input = rows.join(newline);
        if *final_newline && !rows.is_empty() {
            input.push_str(newline);
        }
        fs::write(case_dir.join("input.dat"), input).unwrap();

        let native_run = run({
            let mut command = Command::new(&native);
            command.current_dir(&case_dir);
            command
        });
        fs::rename(
            case_dir.join("output.dat"),
            case_dir.join("native-output.dat"),
        )
        .unwrap_or_else(|err| panic!("native output missing in {name}: {err}"));
        let stage_run = run({
            let mut command = Command::new(java_tool("java"));
            command
                .arg("-XX:-UsePerfData")
                .arg("-cp")
                .arg(&classes)
                .arg("EquivalenceHarness")
                .arg("--disk-run")
                .arg("stage0")
                .arg("--file")
                .arg("IN-FILE=input.dat")
                .arg("--file")
                .arg("OUT-FILE=output.dat")
                .arg("--stdout")
                .arg("stage-stdout.bin")
                .current_dir(&case_dir);
            command
        });

        let native_output = fs::read(case_dir.join("native-output.dat")).unwrap();
        let stage_output = fs::read(case_dir.join("output.dat")).unwrap();
        let stage_stdout = fs::read(case_dir.join("stage-stdout.bin")).unwrap();
        assert_eq!(
            native_run.status.code().unwrap_or(-1),
            stage_run.status.code().unwrap_or(-1),
            "exit code differed in case {name}; native stdout={:?} stage stdout={:?} runner stdout={} runner stderr={}",
            String::from_utf8_lossy(&native_run.stdout),
            String::from_utf8_lossy(&stage_stdout),
            String::from_utf8_lossy(&stage_run.stdout),
            String::from_utf8_lossy(&stage_run.stderr)
        );
        assert_eq!(
            native_output, stage_output,
            "output.dat bytes differed in case {name}"
        );
        assert_eq!(
            native_run.stdout, stage_stdout,
            "DISPLAY stdout differed in case {name}"
        );
    }
}

const REGRESSION_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. REGR.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-TAB-VALUES.
           05  FILLER PIC X(03) VALUE 'AAA'.
           05  FILLER PIC X(03) VALUE 'BBB'.
       01  WS-TAB REDEFINES WS-TAB-VALUES.
           05  WS-TAB-ENTRY PIC X(03) OCCURS 2 TIMES.
       LINKAGE SECTION.
       01  LK-P.
           05  LK-PREF      PIC X(01).
           05  LK-ROUTING   PIC X(04).
           05  LK-PRODUCT   PIC X(04).
           05  LK-OUT-REDEF PIC X(03).
           05  LK-OUT-EXIT  PIC X(01).
           05  LK-OUT-NOT   PIC X(01).
           05  LK-OUT-NUM   PIC X(01).
           05  LK-OUT-EVAL  PIC X(02).
           05  LK-OUT-ABBR  PIC X(01).
       PROCEDURE DIVISION USING LK-P.
       0000-MAIN.
           MOVE WS-TAB-ENTRY(2) TO LK-OUT-REDEF
           MOVE 'N' TO LK-OUT-EXIT LK-OUT-NOT LK-OUT-NUM LK-OUT-ABBR
           MOVE SPACES TO LK-OUT-EVAL
           PERFORM 1000-EXIT-TEST
           PERFORM 2000-NOT-TEST
           PERFORM 3000-NUM-TEST
           PERFORM 4000-EVAL-TEST
           PERFORM 5000-ABBR-TEST
           GOBACK.
       1000-EXIT-TEST.
           IF LK-PREF = 'X'
               MOVE 'Y' TO LK-OUT-EXIT
               EXIT PARAGRAPH
           END-IF
           MOVE 'Z' TO LK-OUT-EXIT.
       2000-NOT-TEST.
           IF NOT (LK-PREF = 'F' OR LK-PREF = 'C')
               MOVE 'Y' TO LK-OUT-NOT
           END-IF.
       3000-NUM-TEST.
           IF LK-ROUTING IS NUMERIC
               MOVE 'Y' TO LK-OUT-NUM
           END-IF.
       4000-EVAL-TEST.
           EVALUATE TRUE
               WHEN LK-PRODUCT = 'AAAA'
                   MOVE 'AA' TO LK-OUT-EVAL
               WHEN LK-PRODUCT = 'BBBB'
                   EVALUATE TRUE
                       WHEN LK-PREF = 'Q'
                           MOVE 'BQ' TO LK-OUT-EVAL
                       WHEN OTHER
                           MOVE 'BO' TO LK-OUT-EVAL
                   END-EVALUATE
           END-EVALUATE
           IF LK-OUT-EVAL = SPACES
               MOVE 'ZZ' TO LK-OUT-EVAL
           END-IF.
       5000-ABBR-TEST.
           IF LK-PRODUCT NOT = 'DDAP' AND 'DDPR'
               MOVE 'Y' TO LK-OUT-ABBR
           END-IF.
"#;

#[test]
fn exit_paragraph_redefines_value_table_and_condition_abbreviations() {
    let dir = temp_dir("regression");
    let program = dir.join("REGR.CBL");
    let out_dir = dir.join("out");
    fs::write(&program, REGRESSION_COBOL).unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate REGR failed");
    assert!(String::from_utf8_lossy(&output.stdout).contains("unhandled=0"));

    // javac must compile the emitted sources cleanly: EXIT PARAGRAPH inside an
    // IF used to emit a bare `return` followed by dead guard statements.
    let classes = out_dir.join("classes");
    fs::create_dir_all(&classes).unwrap();
    let sources: Vec<PathBuf> = [
        "Stage0Program.java",
        "CobolRuntime.java",
        "ProgramContract.java",
    ]
    .iter()
    .map(|name| out_dir.join(name))
    .collect();
    let compile = run({
        let mut command = Command::new(java_tool("javac"));
        command.arg("-J-XX:-UsePerfData").arg("-d").arg(&classes);
        for source in &sources {
            command.arg(source);
        }
        command
    });
    assert_success(&compile, "Stage0Program javac failed");

    let driver = r#"public class RegrDriver {
  private static void run(String pref, String routing, String product) {
    ProgramContext ctx = new ProgramContext();
    byte[] p = new byte[18];
    CobolRuntime.writeAlpha(p, 0, 18, "");
    CobolRuntime.writeAlpha(p, 0, 1, pref);
    CobolRuntime.writeAlpha(p, 1, 4, routing);
    CobolRuntime.writeAlpha(p, 5, 4, product);
    ctx.linkage.put("LK-P", p);
    new Stage0Program().execute(ctx);
    System.out.println(CobolRuntime.hex(p).substring(18));
  }
  public static void main(String[] args) {
    run("X", "12 4", "CCCC");
    run("F", "1234", "BBBB");
    run("C", "12 4", "DDAP");
  }
}
"#;
    let exact = compile_and_run_driver(&dir, &out_dir, "RegrDriver", driver);
    let lines: Vec<&str> = exact.lines().collect();
    assert_eq!(
        lines,
        vec![
            // REDEFINES table 'BBB'; EXIT PARAGRAPH skipped the 'Z' write;
            // NOT (pref F/C) true for 'X'; spaces fail IS NUMERIC;
            // post-EVALUATE IF runs for unmatched product; NOT = abbreviation.
            "42424259594e5a5a59",
            // no exit -> 'Z'; pref 'F' fails the NOT test; digits numeric;
            // nested EVALUATE OTHER branch 'BO'; 'BBBB' waives abbreviation.
            "4242425a4e59424f59",
            // pref 'C' fails the NOT test; 'DDAP' fails NOT = 'DDAP'.
            "4242425a4e4e5a5a4e",
        ],
        "regression driver output differed"
    );
}

#[test]
fn figurative_constants_88_thru_qualified_88_and_evaluate_zeros_match_cobc() {
    let dir = temp_dir("figurative-88-eval");
    let program = dir.join("FIGTEST.CBL");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. FIGTEST.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-HIGH-INIT     PIC X(4) VALUE HIGH-VALUES.
           88  IS-HIGH      VALUE HIGH-VALUES.
       01  WS-ZERO-INIT     PIC X(4) VALUE ZEROS.
       01  WS-STARS-INIT    PIC X(4) VALUE ALL '*'.
       01  WS-CH            PIC X VALUE 'M'.
           88  IS-UPPER     VALUE 'A' THRU 'Z'.
       01  REC-A.
           05  DUP-FLAG     PIC X VALUE 'N'.
               88  REC-A-OK VALUE 'Y'.
       01  REC-B.
           05  DUP-FLAG     PIC X VALUE 'Y'.
               88  REC-B-OK VALUE 'Y'.
       01  WS-ALPHA         PIC X(4) VALUE 'ABCD'.
       01  WS-BUF           PIC X(4) VALUE SPACES.
       01  WS-RES           PIC X(8) VALUE SPACES.
       PROCEDURE DIVISION.
       MAIN-PARA.
           IF IS-HIGH AND WS-HIGH-INIT = HIGH-VALUES
               MOVE 'H' TO WS-RES(1:1)
           END-IF
           IF WS-ZERO-INIT = ZEROS
               MOVE 'Z' TO WS-RES(2:1)
           END-IF
           IF WS-STARS-INIT = ALL '*'
               MOVE 'S' TO WS-RES(3:1)
           END-IF
           IF IS-UPPER
               MOVE 'U' TO WS-RES(4:1)
           END-IF
           IF REC-B-OK AND NOT REC-A-OK
               MOVE 'Q' TO WS-RES(5:1)
           END-IF
           EVALUATE WS-ALPHA
               WHEN ZEROS
                   MOVE 'BAD!' TO WS-BUF
               WHEN 'ABCD'
                   MOVE 'E' TO WS-RES(6:1)
               WHEN OTHER
                   MOVE 'X' TO WS-RES(6:1)
           END-EVALUATE
           MOVE HIGH-VALUES TO WS-BUF
           IF WS-BUF = HIGH-VALUES
               MOVE 'M' TO WS-RES(7:1)
           END-IF
           MOVE ALL 'K' TO WS-BUF
           IF WS-BUF = 'KKKK'
               MOVE 'K' TO WS-RES(8:1)
           END-IF
           DISPLAY "RES=" WS-RES "|" WS-ZERO-INIT "|" WS-STARS-INIT
           STOP RUN.
"#,
    )
    .unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate FIGTEST failed");
    let verified = verify_java(&out_dir, 10, false);
    assert_success(&verified, "verify FIGTEST failed");

    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let stage_text = fs::read_to_string(&stage_stdout).unwrap();
    assert_eq!(stage_text, "RES=HZSUQEMK|0000|****\n");

    if let Some(cobc) = cobc_tool() {
        let native = dir.join("figtest-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command.arg("-x").arg(&program).arg("-o").arg(&native);
            command
        });
        assert_success(&compile, "cobc compile FIGTEST failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native FIGTEST failed");
        assert_eq!(String::from_utf8_lossy(&native_run.stdout), stage_text);
    }
}

/// Subscripted level-88 condition names on an OCCURS table (here a REDEFINES of VALUE
/// FILLERs, searched by index, as in the core-banking AML high-risk-country table) used to
/// translate to the constant `(BigDecimal.ZERO).signum() != 0`: always false, never reported.
#[test]
fn subscripted_88_conditions_match_cobc_and_unresolved_conditions_are_reported() {
    let dir = temp_dir("subscripted-88");
    let program = dir.join("SUB88.CBL");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. SUB88.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  CTRY-VALUES.
           05  FILLER PIC X(03) VALUE 'IRB'.
           05  FILLER PIC X(03) VALUE 'NGG'.
           05  FILLER PIC X(03) VALUE 'HTG'.
       01  CTRY-TABLE REDEFINES CTRY-VALUES.
           05  CTRY-ENTRY OCCURS 3 TIMES INDEXED BY CT-IDX.
               10  CTRY-CODE        PIC X(02).
               10  CTRY-LEVEL       PIC X(01).
                   88  CTRY-BLACK   VALUE 'B'.
                   88  CTRY-GREY    VALUE 'G'.
       01  WS-I             PIC 9 VALUE 1.
       01  WS-WANT          PIC X(02) VALUE 'NG'.
       01  WS-RES           PIC X(8) VALUE ALL '-'.
       PROCEDURE DIVISION.
       MAIN-PARA.
           SET CT-IDX TO 1
           SEARCH CTRY-ENTRY
               AT END CONTINUE
               WHEN CTRY-CODE(CT-IDX) = WS-WANT
                   IF CTRY-GREY(CT-IDX)
                       MOVE 'G' TO WS-RES(1:1)
                   END-IF
                   IF NOT CTRY-BLACK (CT-IDX)
                       MOVE 'N' TO WS-RES(2:1)
                   END-IF
           END-SEARCH
           EVALUATE TRUE
               WHEN CTRY-BLACK(WS-I)
                   MOVE 'B' TO WS-RES(3:1)
               WHEN OTHER
                   MOVE 'X' TO WS-RES(3:1)
           END-EVALUATE
           IF CTRY-GREY(1) OR CTRY-GREY(3)
               MOVE 'O' TO WS-RES(4:1)
           END-IF
           SET CTRY-GREY(1) TO TRUE
           IF CTRY-GREY(WS-I) AND CTRY-LEVEL(2) = 'G'
               MOVE 'S' TO WS-RES(5:1)
           END-IF
           IF CTRY-BLACK(2)
               MOVE 'W' TO WS-RES(6:1)
           END-IF
           DISPLAY "RES=" WS-RES "|" CTRY-VALUES
           STOP RUN.
"#,
    )
    .unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate SUB88 failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("unhandled=0"),
        "unexpected unhandled: {stdout}"
    );
    let source = fs::read_to_string(out_dir.join("Stage0Program.java")).unwrap();
    assert!(
        !source.contains("ZERO).signum() != 0"),
        "a condition was translated to a constant"
    );
    assert_success(&verify_java(&out_dir, 10, false), "verify SUB88 failed");

    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let stage_text = fs::read_to_string(&stage_stdout).unwrap();
    assert_eq!(stage_text, "RES=GNBOS---|IRGNGGHTG\n");

    if let Some(cobc) = cobc_tool() {
        let native = dir.join("sub88-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command.arg("-x").arg(&program).arg("-o").arg(&native);
            command
        });
        assert_success(&compile, "cobc compile SUB88 failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native SUB88 failed");
        assert_eq!(String::from_utf8_lossy(&native_run.stdout), stage_text);
    }

    // A condition the translator cannot resolve is reported, not silently made false.
    let unknown = dir.join("UNK88.CBL");
    fs::write(
        &unknown,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. UNK88.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-RES           PIC X VALUE 'N'.
       PROCEDURE DIVISION.
       MAIN-PARA.
           IF NO-SUCH-CONDITION(1)
               MOVE 'Y' TO WS-RES
           END-IF
           GOBACK.
"#,
    )
    .unwrap();
    let unknown_out = dir.join("unk-out");
    let output = translate(&unknown, &unknown_out);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("unhandled=0"),
        "unresolved condition not reported: {stdout}"
    );
    let manifest = fs::read_to_string(unknown_out.join("manifest.json")).unwrap();
    assert!(
        manifest.contains("condition NO-SUCH-CONDITION"),
        "manifest does not name the unresolved condition: {manifest}"
    );
}

/// `A = 'Y' AND B = 'A' AND NOT WS-IS-CORPORATE` (PAYLIMIT) and `BAL > 0 AND NOT ACCT-CLOSED`
/// (INTACCR) used to expand the negated condition name as an abbreviated relation object:
/// `B NOT = "WS-IS-CORPORATE"`, comparing against the name's spelling, so the exception never
/// applied. Genuine abbreviations (`X = 'A' OR 'B'`, `N > 1 AND NOT 5`) must keep working.
#[test]
fn negated_condition_names_in_combined_conditions_match_cobc() {
    let dir = temp_dir("negated-88-abbrev");
    let program = dir.join("NOT88.CBL");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. NOT88.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-NEW           PIC X VALUE 'Y'.
       01  WS-GROUP         PIC X VALUE 'A'.
       01  WS-CORP-FLAG     PIC X VALUE 'Y'.
           88  WS-IS-CORPORATE  VALUE 'Y'.
       01  WS-BAL           PIC S9(5)V99 COMP-3 VALUE 100.
       01  WS-STATUS        PIC X VALUE 'C'.
           88  ACCT-CLOSED      VALUE 'C'.
           88  ACCT-ESCHEATED   VALUE 'E'.
       01  WS-N             PIC 9 VALUE 3.
       01  WS-RES           PIC X(8) VALUE ALL '-'.
       PROCEDURE DIVISION.
       MAIN-PARA.
           IF WS-NEW = 'Y' AND WS-GROUP = 'A'
              AND NOT WS-IS-CORPORATE
               MOVE 'L' TO WS-RES(1:1)
           END-IF
           IF WS-BAL > 0 AND NOT ACCT-CLOSED AND NOT ACCT-ESCHEATED
               MOVE 'I' TO WS-RES(2:1)
           END-IF
           MOVE 'N' TO WS-CORP-FLAG
           MOVE 'A' TO WS-STATUS
           IF WS-NEW = 'Y' AND WS-GROUP = 'A'
              AND NOT WS-IS-CORPORATE
               MOVE 'R' TO WS-RES(3:1)
           END-IF
           IF WS-BAL > 0 AND NOT ACCT-CLOSED AND NOT ACCT-ESCHEATED
               MOVE 'A' TO WS-RES(4:1)
           END-IF
           IF WS-GROUP = 'B' OR 'A'
               MOVE 'O' TO WS-RES(5:1)
           END-IF
           IF WS-N > 1 AND NOT 5
               MOVE 'N' TO WS-RES(6:1)
           END-IF
           IF WS-N > 1 AND NOT 3
               MOVE 'X' TO WS-RES(7:1)
           END-IF
           DISPLAY "RES=" WS-RES
           STOP RUN.
"#,
    )
    .unwrap();

    let output = translate(&program, &out_dir);
    assert_success(&output, "translate NOT88 failed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("unhandled=0"),
        "unexpected unhandled: {stdout}"
    );
    let source = fs::read_to_string(out_dir.join("Stage0Program.java")).unwrap();
    for name in ["WS-IS-CORPORATE", "ACCT-CLOSED", "ACCT-ESCHEATED"] {
        assert!(
            !source.contains(&format!("\"{name}\")")),
            "{name} was compared as a string literal"
        );
    }
    assert_success(&verify_java(&out_dir, 10, false), "verify NOT88 failed");

    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let stage_text = fs::read_to_string(&stage_stdout).unwrap();
    assert_eq!(stage_text, "RES=--RAONX-\n");

    if let Some(cobc) = cobc_tool() {
        let native = dir.join("not88-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command.arg("-x").arg(&program).arg("-o").arg(&native);
            command
        });
        assert_success(&compile, "cobc compile NOT88 failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native NOT88 failed");
        assert_eq!(String::from_utf8_lossy(&native_run.stdout), stage_text);
    }

    // A name that is neither a data item nor a condition is reported at translation time.
    let unknown = dir.join("UNKNAME.CBL");
    fs::write(
        &unknown,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. UNKNAME.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-A             PIC X(4) VALUE 'ABCD'.
       PROCEDURE DIVISION.
       MAIN-PARA.
           IF WS-A = NO-SUCH-NAME
               DISPLAY 'SAME'
           END-IF
           GOBACK.
"#,
    )
    .unwrap();
    let unknown_out = dir.join("unk-out");
    let output = translate(&unknown, &unknown_out);
    let manifest = fs::read_to_string(unknown_out.join("manifest.json")).unwrap();
    assert!(
        manifest.contains("data name NO-SUCH-NAME"),
        "unresolved data name not reported: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn audit_regressions_cli_guards_batch_collisions_unicode_copy_and_standalone_bypass() {
    let dir = temp_dir("audit-regressions");

    let zero_runs = run({
        let mut command = Command::new(legible_bin());
        command.args(["verify-java", "--dir", dir.to_str().unwrap(), "--runs", "0"]);
        command
    });
    assert_eq!(zero_runs.status.code(), Some(2));

    let help_out = run({
        let mut command = Command::new(legible_bin());
        command.args(["translate", "--help"]);
        command
    });
    assert_eq!(help_out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&help_out.stderr).contains("usage:"));

    let copy_dir = dir.join("copy");
    fs::create_dir_all(&copy_dir).unwrap();
    fs::write(
        copy_dir.join("REPLACING-REC.cpy"),
        "       01  :TAG:-ITEM PIC X(4) VALUE 'OKAY'.\n",
    )
    .unwrap();
    let unicode_prog = dir.join("UNICOPY.cbl");
    fs::write(
        &unicode_prog,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. UNICOPY.\n",
            "      * Ümlaut ß ﬁ comment\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       COPY REPLACING-REC REPLACING ==:TAG:== BY ==WS==.\n",
            "       01  WS-NOTE PIC X(6) VALUE 'ßﬁ'.\n",
            "       01  WS-ODO.\n",
            "           05  WS-LEN PIC 9(2) VALUE 03.\n",
            "           05  WS-ARR PIC X OCCURS 0 TO 10 TIMES\n",
            "               DEPENDING ON WS-LEN.\n",
            "       PROCEDURE DIVISION.\n",
            "           GOBACK.\n",
        ),
    )
    .unwrap();

    let bad_pkg = run({
        let mut command = Command::new(legible_bin());
        command
            .arg("translate")
            .arg(&unicode_prog)
            .arg("--to")
            .arg("java")
            .arg("--package")
            .arg("123-bad")
            .arg("--out-dir")
            .arg(dir.join("badpkg"));
        command
    });
    assert_eq!(bad_pkg.status.code(), Some(2));

    let bb_out = dir.join("bb");
    let bb_res = run({
        let mut command = Command::new(legible_bin());
        command
            .arg("translate")
            .arg(&unicode_prog)
            .arg("--to")
            .arg("java")
            .arg("--copy-path")
            .arg(&copy_dir)
            .arg("--black-box")
            .arg("--out-dir")
            .arg(&bb_out)
            .arg("--javac")
            .arg(java_tool("javac"))
            .arg("--jar")
            .arg(java_tool("jar"));
        command
    });
    assert_success(&bb_res, "black-box translate UNICOPY failed");
    let layout_txt = fs::read_to_string(bb_out.join("layout.txt")).unwrap();
    assert!(layout_txt.contains("WS-ITEM"), "{layout_txt}");
    assert!(
        layout_txt.contains("OCCURS 0..10 DEPENDING-ON WS-LEN stride=1"),
        "{layout_txt}"
    );

    fs::write(
        bb_out.join("CandidateProgram.java"),
        r#"public class CandidateProgram implements ProgramContract {
  @Override public void execute(ProgramContext ctx) { Helper.run(ctx); }
}
"#,
    )
    .unwrap();
    fs::write(
        bb_out.join("Helper.java"),
        r#"class Helper {
  static void run(ProgramContract.ProgramContext ctx) { new \u0053tage0Program().execute(ctx); }
}
"#,
    )
    .unwrap();
    let bypass = verify_java(&bb_out, 5, true);
    assert!(
        !bypass.status.success(),
        "helper unicode delegation must fail"
    );
    assert!(
        String::from_utf8_lossy(&bypass.stderr).contains("references Stage0Program"),
        "expected standalone rejection: {}",
        String::from_utf8_lossy(&bypass.stderr)
    );

    let batch_src = dir.join("batch-src");
    fs::create_dir_all(batch_src.join("a")).unwrap();
    fs::create_dir_all(batch_src.join("b")).unwrap();
    let dup_cobol = concat!(
        "       IDENTIFICATION DIVISION.\n",
        "       PROGRAM-ID. DUPID.\n",
        "       PROCEDURE DIVISION.\n",
        "           GOBACK.\n",
    );
    fs::write(batch_src.join("a/one.cbl"), dup_cobol).unwrap();
    fs::write(batch_src.join("b/two.cbl"), dup_cobol).unwrap();
    let batch_out = dir.join("batch-out");
    let batch_res = run({
        let mut command = Command::new(legible_bin());
        command
            .arg("translate")
            .arg("--batch")
            .arg(&batch_src)
            .arg("--to")
            .arg("java")
            .arg("--black-box")
            .arg("--jobs")
            .arg("2")
            .arg("--out-dir")
            .arg(&batch_out)
            .arg("--javac")
            .arg(java_tool("javac"))
            .arg("--jar")
            .arg(java_tool("jar"));
        command
    });
    assert_success(
        &batch_res,
        "batch translate with duplicate PROGRAM-ID failed",
    );
    let entries = fs::read_dir(&batch_out).unwrap().count();
    assert_eq!(entries, 2, "expected 2 distinct output directories");
}

fn run_unit_program(name: &str, initial: bool) -> String {
    format!(
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. {name}{initial}.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-CALLS          PIC 9(3) VALUE 0.
       01  WS-TABLE-VALUES   PIC X(3) VALUE 'ABC'.
       01  WS-TABLE REDEFINES WS-TABLE-VALUES.
           05  WS-ENTRY PIC X OCCURS 3 TIMES INDEXED BY WS-IDX.
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-KEY    PIC X.
           05  LK-COUNT  PIC 9(3).
           05  LK-FOUND  PIC X.
       PROCEDURE DIVISION USING LK-PARMS.
       MAIN-PARA.
           ADD 1 TO WS-CALLS
           IF WS-CALLS = 1
               SET WS-IDX TO 1
           END-IF
           MOVE WS-CALLS TO LK-COUNT
           MOVE 'N' TO LK-FOUND
           SEARCH WS-ENTRY
               WHEN WS-ENTRY(WS-IDX) = LK-KEY
                   MOVE 'Y' TO LK-FOUND
           END-SEARCH
           GOBACK.
"#,
        initial = if initial { " IS INITIAL" } else { "" }
    )
}

/// WORKING-STORAGE and INDEXED BY values persist across CALLs within a run unit; a serial
/// SEARCH continues from the current index and leaves it past the table when it fails;
/// IS INITIAL programs start fresh on every CALL. Expected values are GnuCOBOL 3.2 output.
#[test]
fn run_unit_state_persists_across_calls_unless_is_initial() {
    let dir = temp_dir("run-unit-state");
    let driver = r#"public class RunUnitDriver {
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    StringBuilder out = new StringBuilder();
    for (char key : "BAC".toCharArray()) {
      byte[] parms = ctx.arg(0, "LK-PARMS", 5);
      parms[0] = (byte) key;
      new Stage0Program().execute(ctx);
      out.append(new String(parms, java.nio.charset.StandardCharsets.ISO_8859_1)).append('\n');
    }
    System.out.print(out);
  }
}
"#;
    let mut sources = Vec::new();
    for (name, initial, expected) in [
        ("RUNUNIT", false, "B001Y\nA002N\nC003N\n"),
        ("RUNINIT", true, "B001Y\nA001Y\nC001Y\n"),
    ] {
        let program = dir.join(format!("{name}.cbl"));
        fs::write(&program, run_unit_program(name, initial)).unwrap();
        sources.push(program.clone());
        let out_dir = dir.join(name);
        assert_success(&translate(&program, &out_dir), "translate failed");
        // compiles the project into out_dir/classes; single-call fuzzing must still pass
        assert_success(&verify_java(&out_dir, 50, false), "verify-java failed");
        let test_dir = dir.join(format!("{name}-driver"));
        fs::create_dir_all(&test_dir).unwrap();
        let stage0 = compile_and_run_driver(&test_dir, &out_dir, "RunUnitDriver", driver);
        assert_eq!(stage0, expected, "{name}: Stage-0 run-unit behaviour");
    }

    if let Some(cobc) = cobc_tool() {
        let main = dir.join("DRV.cbl");
        fs::write(
            &main,
            r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. DRV.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-PARMS.
           05  WS-KEY    PIC X.
           05  WS-COUNT  PIC 9(3).
           05  WS-FOUND  PIC X.
       01  WS-KEYS   PIC X(3) VALUE 'BAC'.
       01  WS-I      PIC 9.
       PROCEDURE DIVISION.
           PERFORM VARYING WS-I FROM 1 BY 1 UNTIL WS-I > 3
               MOVE WS-KEYS(WS-I:1) TO WS-KEY
               CALL 'RUNUNIT' USING WS-PARMS
               DISPLAY WS-PARMS
           END-PERFORM
           PERFORM VARYING WS-I FROM 1 BY 1 UNTIL WS-I > 3
               MOVE WS-KEYS(WS-I:1) TO WS-KEY
               CALL 'RUNINIT' USING WS-PARMS
               DISPLAY WS-PARMS
           END-PERFORM
           STOP RUN.
"#,
        )
        .unwrap();
        let native = dir.join("drv-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command
                .arg("-x")
                .arg("-o")
                .arg(&native)
                .arg(&main)
                .args(&sources);
            command
        });
        assert_success(&compile, "cobc compile run-unit driver failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native run-unit driver failed");
        assert_eq!(
            String::from_utf8_lossy(&native_run.stdout),
            "B001Y\nA002N\nC003N\nB001Y\nA001Y\nC001Y\n"
        );
    }
}

/// Intrinsic functions used by the core-banking, CardDemo and GenApp corpora. Expected values
/// are GnuCOBOL 3.2 output; a differential run over 10,800 random inputs also matched cobc.
/// An intrinsic the translator does not implement is reported, not silently replaced.
#[test]
fn intrinsics_match_cobc_and_unknown_intrinsics_are_reported() {
    let dir = temp_dir("intrinsics");
    let program = dir.join("INTRINS.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. INTRINS.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  A          PIC S9(5)V99 VALUE -52719.95.
       01  B          PIC S9(5)V99 VALUE +47732.56.
       01  D1         PIC 9(8) VALUE 20260930.
       01  D2         PIC 9(8) VALUE 20230229.
       01  T1         PIC X(12) VALUE '  -12.50 CR'.
       01  T2         PIC X(12) VALUE '$1,234.56'.
       01  T3         PIC X(12) VALUE '1C'.
       01  R          PIC S9(8)V99 SIGN LEADING SEPARATE.
       01  N          PIC S9(8) SIGN LEADING SEPARATE.
       01  S          PIC X(20).
       PROCEDURE DIVISION.
       MAIN-PARA.
           COMPUTE R = FUNCTION MOD(A, B)
           DISPLAY 'MOD=' R
           COMPUTE R = FUNCTION REM(A B)
           DISPLAY 'REM=' R
           COMPUTE N = FUNCTION INTEGER(A)
           DISPLAY 'INT=' N
           COMPUTE N = FUNCTION INTEGER-PART(A)
           DISPLAY 'IPT=' N
           COMPUTE N = FUNCTION INTEGER-OF-DATE(D1)
           DISPLAY 'IOD=' N
           COMPUTE N = FUNCTION DATE-OF-INTEGER(N + 15)
           DISPLAY 'DOI=' N
           COMPUTE N = FUNCTION TEST-DATE-YYYYMMDD(D2)
           DISPLAY 'TDY=' N
           IF FUNCTION TEST-DATE-YYYYMMDD(D1) = 0
               DISPLAY 'VALID'
           END-IF
           COMPUTE N = FUNCTION TEST-NUMVAL(T1)
           DISPLAY 'TNV1=' N
           COMPUTE N = FUNCTION TEST-NUMVAL(T2)
           DISPLAY 'TNV2=' N
           COMPUTE N = FUNCTION TEST-NUMVAL-C(T2)
           DISPLAY 'TNC2=' N
           COMPUTE N = FUNCTION TEST-NUMVAL(T3)
           DISPLAY 'TNV3=' N
           MOVE SPACES TO S
           STRING '<' FUNCTION TRIM(T1) '>' DELIMITED BY SIZE INTO S
           DISPLAY 'STR=' S '|'
           DISPLAY 'DSP=' FUNCTION TRIM(T2) '|'
           STOP RUN.
"#,
    )
    .unwrap();
    let output = translate(&program, &out_dir);
    assert_success(&output, "translate INTRINS failed");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("unhandled=0"),
        "all intrinsics in INTRINS are implemented"
    );
    assert_success(&verify_java(&out_dir, 10, false), "verify INTRINS failed");
    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let expected = "MOD=+00042745.17\nREM=-00004987.39\nINT=-00052720\nIPT=-00052719\n\
IOD=+00155501\nDOI=+20261015\nTDY=+00000003\nVALID\nTNV1=+00000010\nTNV2=+00000001\n\
TNC2=+00000000\nTNV3=+00000003\nSTR=<-12.50 CR>         |\nDSP=$1,234.56|\n";
    let stage_text = fs::read_to_string(&stage_stdout).unwrap();
    assert_eq!(stage_text, expected);

    if let Some(cobc) = cobc_tool() {
        let native = dir.join("intrins-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command.arg("-x").arg(&program).arg("-o").arg(&native);
            command
        });
        assert_success(&compile, "cobc compile INTRINS failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native INTRINS failed");
        assert_eq!(String::from_utf8_lossy(&native_run.stdout), expected);
    }

    // RANDOM has no deterministic equivalent: it must be reported, not replaced by zero.
    let unknown = dir.join("UNKNOWNF.cbl");
    fs::write(
        &unknown,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. UNKNOWNF.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  R          PIC 9V9(4).
       PROCEDURE DIVISION.
       MAIN-PARA.
           COMPUTE R = FUNCTION RANDOM(7)
           DISPLAY R
           STOP RUN.
"#,
    )
    .unwrap();
    let unknown_out = dir.join("unknown-out");
    let output = translate(&unknown, &unknown_out);
    assert_success(&output, "translate UNKNOWNF failed");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("unhandled=1"),
        "FUNCTION RANDOM must be reported as unhandled: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stage0 = fs::read_to_string(unknown_out.join("Stage0Program.java")).unwrap();
    assert!(stage0.contains("CobolRuntime.unhandledNumeric(st.ctx.env"));
    assert!(stage0.contains("FUNCTION RANDOM(7)"));
}

/// Numeric editing: floating insertion strings (`-(7)9.99`, `+++,++9.99`, `$$$,$$9.99`,
/// `----.--`), CR/DB, asterisk fill, B insertion, and a decimal point inside the picture
/// (`9999.99-`). Expected output is GnuCOBOL 3.2; differential runs over 864 picture/value
/// pairs matched it except where a value overflows the field (see FINDINGS.md).
#[test]
fn numeric_edited_pictures_match_cobc() {
    let dir = temp_dir("numeric-edited");
    let program = dir.join("EDITPIC.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. EDITPIC.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  E1         PIC -(7)9.99.
       01  E2         PIC +++,++9.99.
       01  E3         PIC $$$,$$9.99.
       01  E4         PIC ZZZ9.99CR.
       01  E5         PIC ZZZ9.99DB.
       01  E6         PIC ***,***.**.
       01  E7         PIC 9999.99-.
       01  E8         PIC ----.--.
       01  E9         PIC 99B99B99.
       01  E10        PIC Z9.99-.
       01  VALS.
           05 FILLER PIC S9(7)V9(3) VALUE 0.
           05 FILLER PIC S9(7)V9(3) VALUE -5.
           05 FILLER PIC S9(7)V9(3) VALUE 0.05.
           05 FILLER PIC S9(7)V9(3) VALUE -1234.56.
           05 FILLER PIC S9(7)V9(3) VALUE -0.004.
       01  VALS-R REDEFINES VALS.
           05 V PIC S9(7)V9(3) OCCURS 5.
       01  I PIC 9.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM VARYING I FROM 1 BY 1 UNTIL I > 5
               MOVE V(I) TO E1 E2 E3 E4 E5 E6 E7 E8 E9 E10
               DISPLAY '[' E1 '|' E2 '|' E3 '|' E4 '|' E5 ']'
               DISPLAY '[' E6 '|' E7 '|' E8 '|' E9 '|' E10 ']'
           END-PERFORM
           STOP RUN.
"#,
    )
    .unwrap();
    let output = translate(&program, &out_dir);
    assert_success(&output, "translate EDITPIC failed");
    assert_success(&verify_java(&out_dir, 10, false), "verify EDITPIC failed");
    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let expected = "[       0.00|     +0.00|     $0.00|   0.00  |   0.00  ]\n\
[*******.**|0000.00 |       |00 00 00| 0.00 ]\n\
[      -5.00|     -5.00|     $5.00|   5.00CR|   5.00DB]\n\
[******5.00|0005.00-|  -5.00|00 00 05| 5.00-]\n\
[       0.05|     +0.05|     $0.05|   0.05  |   0.05  ]\n\
[*******.05|0000.05 |    .05|00 00 00| 0.05 ]\n\
[   -1234.56| -1,234.56| $1,234.56|1234.56CR|1234.56DB]\n\
[**1,234.56|1234.56-|-234.56|00 12 34|34.56-]\n\
[       0.00|     +0.00|     $0.00|   0.00  |   0.00  ]\n\
[*******.**|0000.00-|       |00 00 00| 0.00-]\n";
    assert_eq!(fs::read_to_string(&stage_stdout).unwrap(), expected);
    if let Some(cobc) = cobc_tool() {
        let native = dir.join("editpic-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command.arg("-x").arg(&program).arg("-o").arg(&native);
            command
        });
        assert_success(&compile, "cobc compile EDITPIC failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native EDITPIC failed");
        assert_eq!(String::from_utf8_lossy(&native_run.stdout), expected);
    }
}

/// A run that exceeds the statement budget must fail loudly, never stop silently with RC 0.
/// The disk runner's default budget is large enough for real batch runs; `--max-steps`
/// lowers it.
#[test]
fn step_budget_exhaustion_is_reported_not_silent() {
    let dir = temp_dir("step-budget");
    let program = dir.join("LONGLOOP.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. LONGLOOP.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-I       PIC 9(7) VALUE 0.
       01  WS-SUM     PIC 9(12) VALUE 0.
       PROCEDURE DIVISION.
       MAIN-PARA.
           PERFORM VARYING WS-I FROM 1 BY 1 UNTIL WS-I > 200000
               ADD WS-I TO WS-SUM
           END-PERFORM
           DISPLAY WS-SUM
           STOP RUN.
"#,
    )
    .unwrap();
    assert_success(&translate(&program, &out_dir), "translate LONGLOOP failed");
    assert_success(&verify_java(&out_dir, 3, false), "verify LONGLOOP failed");
    let disk_run = |extra: &[&str]| {
        run({
            let mut command = Command::new(java_tool("java"));
            command
                .arg("-XX:-UsePerfData")
                .arg("-cp")
                .arg(out_dir.join("classes"))
                .arg("EquivalenceHarness")
                .arg("--disk-run")
                .arg("stage0")
                .args(extra)
                .current_dir(&dir);
            command
        })
    };
    // 200,000 iterations: beyond the old silent caps (25,000 steps, 100,000 loop passes)
    let full = disk_run(&[]);
    assert_success(&full, "full LONGLOOP run failed");
    let full_stdout = String::from_utf8_lossy(&full.stdout);
    assert!(full_stdout.starts_with("020000100000\n"), "{full_stdout}");
    assert!(full_stdout.contains("RETURN_CODE=0"));

    let capped = disk_run(&["--max-steps", "1000"]);
    assert!(!capped.status.success(), "exhausted budget must not exit 0");
    let capped_stdout = String::from_utf8_lossy(&capped.stdout);
    assert!(
        capped_stdout.contains("disk-run error=step-budget-exhausted max-steps=1000"),
        "{capped_stdout}"
    );
}

/// STRING: every DELIMITED phrase is concatenated (each source cut at its delimiter, SIZE takes
/// it whole), the target is not space-filled, transfer stops at the end of the target, and
/// WITH POINTER is read and updated. Before, only the sources ahead of the first DELIMITED were
/// used and the target was padded. A quoted comma is a literal, not a separator. Expected
/// output is GnuCOBOL 3.2.
#[test]
fn string_statement_matches_cobc() {
    let dir = temp_dir("string-stmt");
    let program = dir.join("STRTEST.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. STRTEST.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  FIRST-NAME   PIC X(10) VALUE 'ADA'.
       01  LAST-NAME    PIC X(12) VALUE 'LOVELACE'.
       01  CITY         PIC X(15) VALUE 'LONDON, UK'.
       01  CSV          PIC X(20) VALUE 'ALPHA;BETA;GAMMA'.
       01  SEMI         PIC X VALUE ';'.
       01  AMT          PIC 9(4) VALUE 42.
       01  T            PIC X(24).
       01  SHORT-T      PIC X(8).
       01  PTR          PIC 99.
       PROCEDURE DIVISION.
       MAIN-PARA.
           MOVE ALL '*' TO T
           STRING FIRST-NAME DELIMITED BY SPACE
                  ' ' DELIMITED BY SIZE
                  LAST-NAME DELIMITED BY SPACE
                  ' OF ' DELIMITED BY SIZE
                  CITY DELIMITED BY ','
                  INTO T
           DISPLAY '1[' T ']'
           MOVE ALL '-' TO T
           STRING CSV DELIMITED BY SEMI
                  '|' AMT '|' DELIMITED BY SIZE
                  CSV DELIMITED BY 'GAMMA'
                  INTO T
           DISPLAY '2[' T ']'
           MOVE SPACES TO SHORT-T
           STRING LAST-NAME FIRST-NAME DELIMITED BY SIZE INTO SHORT-T
           DISPLAY '3[' SHORT-T ']'
           MOVE ALL '.' TO T
           MOVE 5 TO PTR
           STRING 'AB' DELIMITED BY SIZE INTO T WITH POINTER PTR
           DISPLAY '4[' T '] ' PTR
           STRING FIRST-NAME DELIMITED BY SPACES INTO T
               WITH POINTER PTR
           DISPLAY '5[' T '] ' PTR
           MOVE 30 TO PTR
           STRING 'ZZ' DELIMITED BY SIZE INTO T WITH POINTER PTR
           DISPLAY '6[' T '] ' PTR
           MOVE ALL '#' TO T
           STRING CITY DELIMITED BY 'XYZ' INTO T
           DISPLAY '7[' T ']'
           MOVE ALL '#' TO T
           STRING '   LEAD' DELIMITED BY SPACE 'END' DELIMITED BY SIZE
                  INTO T
           DISPLAY '8[' T ']'
           DISPLAY 'A' ',' 'B'
           STOP RUN.
"#,
    )
    .unwrap();
    let output = translate(&program, &out_dir);
    assert_success(&output, "translate STRTEST failed");
    assert!(String::from_utf8_lossy(&output.stdout).contains("unhandled=0"));
    assert_success(&verify_java(&out_dir, 10, false), "verify STRTEST failed");
    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let expected = "1[ADA LOVELACE OF LONDON**]\n\
2[ALPHA|0042|ALPHA;BETA;--]\n\
3[LOVELACE]\n\
4[....AB..................] 07\n\
5[....ABADA...............] 10\n\
6[....ABADA...............] 30\n\
7[LONDON, UK     #########]\n\
8[END#####################]\n\
A,B\n";
    assert_eq!(fs::read_to_string(&stage_stdout).unwrap(), expected);
    if let Some(cobc) = cobc_tool() {
        let native = dir.join("strtest-native");
        let compile = run({
            let mut command = Command::new(&cobc);
            command.arg("-x").arg(&program).arg("-o").arg(&native);
            command
        });
        assert_success(&compile, "cobc compile STRTEST failed");
        let native_run = run(Command::new(&native));
        assert_success(&native_run, "native STRTEST failed");
        assert_eq!(String::from_utf8_lossy(&native_run.stdout), expected);
    }
}

/// LOCAL-STORAGE is initialised on every CALL while WORKING-STORAGE persists for the run unit.
/// Expected values are GnuCOBOL 3.2 output (001001, 002001, 003001).
#[test]
fn local_storage_resets_every_call_working_storage_persists() {
    let dir = temp_dir("local-storage");
    let program = dir.join("LSPROG.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. LSPROG.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-CALLS          PIC 9(3) VALUE 0.
       LOCAL-STORAGE SECTION.
       01  LS-CALLS          PIC 9(3) VALUE 0.
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-WS         PIC 9(3).
           05  LK-LS         PIC 9(3).
       PROCEDURE DIVISION USING LK-PARMS.
       MAIN-PARA.
           ADD 1 TO WS-CALLS
           ADD 1 TO LS-CALLS
           MOVE WS-CALLS TO LK-WS
           MOVE LS-CALLS TO LK-LS
           GOBACK.
"#,
    )
    .unwrap();
    assert_success(&translate(&program, &out_dir), "translate LSPROG failed");
    assert_success(&verify_java(&out_dir, 20, false), "verify LSPROG failed");
    let driver = r#"public class LocalStorageDriver {
  public static void main(String[] args) {
    ProgramContext ctx = new ProgramContext();
    StringBuilder out = new StringBuilder();
    for (int call = 0; call < 3; call++) {
      byte[] parms = ctx.arg(0, "LK-PARMS", 6);
      new Stage0Program().execute(ctx);
      out.append(new String(parms, java.nio.charset.StandardCharsets.ISO_8859_1)).append('\n');
    }
    System.out.print(out);
  }
}
"#;
    let test_dir = dir.join("driver");
    fs::create_dir_all(&test_dir).unwrap();
    let output = compile_and_run_driver(&test_dir, &out_dir, "LocalStorageDriver", driver);
    assert_eq!(output, "001001\n002001\n003001\n");
}

/// NUMVAL / NUMVAL-C follow GnuCOBOL 3.2: digits wherever they occur, the first '.' is the
/// point, the first sign decides, CR/DB makes the value negative and ends the scan. Expected
/// output is cobc's; a differential run over 20,000 random strings also matched it.
#[test]
fn numval_matches_cobc() {
    let dir = temp_dir("numval");
    let program = dir.join("NV.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. NV.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  S PIC X(12).
       01  R PIC S9(9)V9(4) SIGN LEADING SEPARATE.
       PROCEDURE DIVISION.
           MOVE '12.50 CR' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '123-' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '1 23' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '  -12.50  ' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '+ 7' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '12.50 DB' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '12.50-' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '1,234.56' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '$1,234.56' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '-$12.34' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '$-12.34' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '1A3' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '-' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '.5' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '5.' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '  12  ' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '0.004-' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '12cr' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '1.2.3' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '99999999.99' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '-0' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           MOVE '1C' TO S
           COMPUTE R = FUNCTION NUMVAL(S)
           DISPLAY 'N  [' S '] ' R
           COMPUTE R = FUNCTION NUMVAL-C(S)
           DISPLAY 'NC [' S '] ' R
           STOP RUN.
"#,
    )
    .unwrap();
    assert_success(&translate(&program, &out_dir), "translate NV failed");
    assert_success(&verify_java(&out_dir, 5, false), "verify NV failed");
    let stage_stdout = dir.join("stage-stdout.txt");
    let stage_run = run({
        let mut command = Command::new(java_tool("java"));
        command
            .arg("-XX:-UsePerfData")
            .arg("-cp")
            .arg(out_dir.join("classes"))
            .arg("EquivalenceHarness")
            .arg("--disk-run")
            .arg("stage0")
            .arg("--stdout")
            .arg(&stage_stdout)
            .current_dir(&dir);
        command
    });
    assert_success(&stage_run, "Stage0 disk-run failed");
    let expected = "N  [12.50 CR    ] -000000012.5000\n\
NC [12.50 CR    ] -000000012.5000\n\
N  [123-        ] -000000123.0000\n\
NC [123-        ] -000000123.0000\n\
N  [1 23        ] +000000123.0000\n\
NC [1 23        ] +000000123.0000\n\
N  [  -12.50    ] -000000012.5000\n\
NC [  -12.50    ] -000000012.5000\n\
N  [+ 7         ] +000000007.0000\n\
NC [+ 7         ] +000000007.0000\n\
N  [12.50 DB    ] -000000012.5000\n\
NC [12.50 DB    ] -000000012.5000\n\
N  [12.50-      ] -000000012.5000\n\
NC [12.50-      ] -000000012.5000\n\
N  [1,234.56    ] +000001234.5600\n\
NC [1,234.56    ] +000001234.5600\n\
N  [$1,234.56   ] +000001234.5600\n\
NC [$1,234.56   ] +000001234.5600\n\
N  [-$12.34     ] -000000012.3400\n\
NC [-$12.34     ] -000000012.3400\n\
N  [$-12.34     ] -000000012.3400\n\
NC [$-12.34     ] -000000012.3400\n\
N  [1A3         ] +000000013.0000\n\
NC [1A3         ] +000000013.0000\n\
N  [            ] +000000000.0000\n\
NC [            ] +000000000.0000\n\
N  [-           ] +000000000.0000\n\
NC [-           ] +000000000.0000\n\
N  [.5          ] +000000000.5000\n\
NC [.5          ] +000000000.5000\n\
N  [5.          ] +000000005.0000\n\
NC [5.          ] +000000005.0000\n\
N  [  12        ] +000000012.0000\n\
NC [  12        ] +000000012.0000\n\
N  [0.004-      ] -000000000.0040\n\
NC [0.004-      ] -000000000.0040\n\
N  [12cr        ] -000000012.0000\n\
NC [12cr        ] -000000012.0000\n\
N  [1.2.3       ] +000000001.2300\n\
NC [1.2.3       ] +000000001.2300\n\
N  [99999999.99 ] +099999999.9900\n\
NC [99999999.99 ] +099999999.9900\n\
N  [-0          ] +000000000.0000\n\
NC [-0          ] +000000000.0000\n\
N  [1C          ] +000000001.0000\n\
NC [1C          ] +000000001.0000\n";
    assert_eq!(fs::read_to_string(&stage_stdout).unwrap(), expected);
}

/// The smallest statement budget that is not reported as exhausted must yield the complete
/// result (no off-by-one), one less must be reported, and the flag must not stick when a
/// context is reused for a later call.
#[test]
fn step_budget_boundary_is_exact_and_flag_resets() {
    let dir = temp_dir("step-boundary");
    let program = dir.join("SUMLOOP.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. SUMLOOP.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-I       PIC 9(3).
       LINKAGE SECTION.
       01  LK-SUM     PIC 9(6).
       PROCEDURE DIVISION USING LK-SUM.
       MAIN-PARA.
           MOVE 0 TO LK-SUM
           PERFORM VARYING WS-I FROM 1 BY 1 UNTIL WS-I > 100
               ADD WS-I TO LK-SUM
           END-PERFORM
           GOBACK.
"#,
    )
    .unwrap();
    assert_success(&translate(&program, &out_dir), "translate SUMLOOP failed");
    assert_success(&verify_java(&out_dir, 3, false), "verify SUMLOOP failed");
    let driver = r#"public class BudgetDriver {
  static String run(int budget, ProgramContext ctx) {
    ctx.maxSteps = budget;
    byte[] sum = ctx.arg(0, "LK-SUM", 6);
    new Stage0Program().execute(ctx);
    return new String(sum, java.nio.charset.StandardCharsets.ISO_8859_1) + (ctx.stepBudgetExhausted ? "!" : "");
  }
  public static void main(String[] args) {
    int minimal = -1;
    for (int budget = 1; budget < 100000; budget++) {
      if (!run(budget, new ProgramContext()).endsWith("!")) { minimal = budget; break; }
    }
    StringBuilder out = new StringBuilder();
    out.append(run(minimal, new ProgramContext())).append('\n');
    out.append(run(minimal - 1, new ProgramContext())).append('\n');
    ProgramContext reused = new ProgramContext();
    out.append(run(minimal - 1, reused)).append('\n');
    out.append(run(minimal, reused)).append('\n');
    System.out.print(out);
  }
}
"#;
    let test_dir = dir.join("driver");
    fs::create_dir_all(&test_dir).unwrap();
    let output = compile_and_run_driver(&test_dir, &out_dir, "BudgetDriver", driver);
    let lines: Vec<&str> = output.lines().collect();
    assert_eq!(
        lines[0], "005050",
        "minimal budget must complete the run: {output}"
    );
    assert!(
        lines[1].ends_with('!'),
        "one step less must be reported: {output}"
    );
    assert!(lines[2].ends_with('!'), "{output}");
    assert_eq!(
        lines[3], "005050",
        "flag must reset on a reused context: {output}"
    );
}

/// manifest.json lists each item's 88-level values (both ends of a THRU range), so tools can
/// derive valid input domains by field name without re-parsing the COBOL source.
#[test]
fn manifest_lists_88_level_condition_values() {
    let dir = temp_dir("manifest-88");
    let program = dir.join("COND88.cbl");
    let out_dir = dir.join("out");
    fs::write(
        &program,
        r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. COND88.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-SCORE      PIC 9(3) VALUE 0.
           88  WS-LOW            VALUE 0 THRU 49.
           88  WS-HIGH           VALUE 90 THRU 100.
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-TYPE   PIC X.
               88  LK-BOOK       VALUE 'B'.
               88  LK-ANY-ACH    VALUE 'A' 'S'.
           05  LK-NAME   PIC X(5).
       PROCEDURE DIVISION USING LK-PARMS.
           GOBACK.
"#,
    )
    .unwrap();
    assert_success(&translate(&program, &out_dir), "translate COND88 failed");
    let manifest = fs::read_to_string(out_dir.join("manifest.json")).unwrap();
    assert!(manifest_object(&manifest, "LK-TYPE OF LK-PARMS")
        .contains("\"condition_values\":[\"B\",\"A\",\"S\"]"));
    assert!(manifest_object(&manifest, "WS-SCORE")
        .contains("\"condition_values\":[\"0\",\"49\",\"90\",\"100\"]"));
    assert!(manifest_object(&manifest, "LK-NAME OF LK-PARMS").contains("\"condition_values\":[]"));
}

fn verify_java_with(out_dir: &Path, runs: u32, extra: &[&str]) -> Output {
    let mut command = Command::new(legible_bin());
    command
        .arg("verify-java")
        .arg("--dir")
        .arg(out_dir)
        .arg("--runs")
        .arg(runs.to_string())
        .arg("--concise")
        .arg("--javac")
        .arg(java_tool("javac"))
        .arg("--java")
        .arg(java_tool("java"))
        .args(extra);
    run(command)
}

/// The first status line of a verify-java run without its timing, e.g. "status=mismatch run=3 seed=1".
fn verify_status(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("verify-java "))
        .unwrap_or_else(|| {
            panic!(
                "no verify-java status\nstdout:\n{stdout}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
    line.split(" elapsed_ms=")
        .next()
        .unwrap_or(line)
        .to_string()
}

/// Translates `source` and installs its Stage-0 translation as out_dir/CandidateProgram.java.
fn install_translated_candidate(dir: &Path, name: &str, source: &str, out_dir: &Path) {
    let program = dir.join(format!("{name}.cbl"));
    fs::write(&program, source).unwrap();
    let candidate_dir = dir.join(format!("{name}-candidate"));
    assert_success(
        &translate(&program, &candidate_dir),
        "candidate translate failed",
    );
    let stage0 = fs::read_to_string(candidate_dir.join("Stage0Program.java")).unwrap();
    fs::write(
        out_dir.join("CandidateProgram.java"),
        stage0.replacen(
            "public class Stage0Program",
            "public class CandidateProgram",
            1,
        ),
    )
    .unwrap();
}

// The limit is a WORKING-STORAGE VALUE, so the stock fuzzer's literal dictionary does not have it.
const BOUNDS_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. BOUNDS.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-LIMIT         PIC 9(6) VALUE 123457.
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-AMOUNT    PIC 9(6).
           05  LK-FLAG      PIC X.
       PROCEDURE DIVISION USING LK-PARMS.
           IF LK-AMOUNT > WS-LIMIT
               MOVE 'Y' TO LK-FLAG
           ELSE
               MOVE 'N' TO LK-FLAG
           END-IF
           GOBACK.
"#;

#[test]
fn boundary_and_search_contracts_reach_a_hidden_comparison_limit() {
    let dir = temp_dir("contract-boundary");
    let program = dir.join("BOUNDS.cbl");
    fs::write(&program, BOUNDS_COBOL).unwrap();
    let out_dir = dir.join("out");
    assert_success(&translate(&program, &out_dir), "translate failed");
    // off by one at the limit: differs from the original only when LK-AMOUNT = 123457
    let mutant = BOUNDS_COBOL.replace("IF LK-AMOUNT > WS-LIMIT", "IF LK-AMOUNT >= WS-LIMIT");
    install_translated_candidate(&dir, "BOUNDSM", &mutant, &out_dir);

    let stock = verify_java_with(&out_dir, 2000, &[]);
    assert_eq!(
        verify_status(&stock),
        "status=ok runs=2000",
        "stock fuzzer reached the limit; the test no longer discriminates"
    );
    for contract in ["--boundary", "--search"] {
        let caught = verify_java_with(&out_dir, 2000, &[contract]);
        assert!(
            verify_status(&caught).starts_with("status=mismatch"),
            "{contract} missed the boundary mutant: {}",
            verify_status(&caught)
        );
    }

    // black-box: the contracts live in the generated harness, which ships inside oracle.jar
    let black_box = dir.join("black-box");
    assert_success(
        &translate_black_box(&program, &black_box),
        "black-box translate failed",
    );
    assert!(!black_box.join("Stage0Program.java").exists());
    install_translated_candidate(&dir, "BOUNDSB", &mutant, &black_box);
    let stock = verify_java_with(&black_box, 2000, &[]);
    assert_eq!(verify_status(&stock), "status=ok runs=2000");
    let caught = verify_java_with(&black_box, 2000, &["--boundary"]);
    assert!(
        verify_status(&caught).starts_with("status=mismatch"),
        "black-box --boundary missed the mutant"
    );
}

const SECRET_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. SECRET.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-KEY           PIC X(4) VALUE 'XQ7Z'.
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-CODE      PIC X(4).
           05  LK-OUT       PIC 9.
       PROCEDURE DIVISION USING LK-PARMS.
           MOVE 0 TO LK-OUT
           IF LK-CODE = WS-KEY
               MOVE 1 TO LK-OUT
           END-IF
           GOBACK.
"#;

#[test]
fn recorded_and_domain_contracts_supply_values_only_real_inputs_carry() {
    let dir = temp_dir("contract-recorded");
    let program = dir.join("SECRET.cbl");
    fs::write(&program, SECRET_COBOL).unwrap();
    let out_dir = dir.join("out");
    assert_success(&translate(&program, &out_dir), "translate failed");
    install_translated_candidate(
        &dir,
        "SECRETM",
        &SECRET_COBOL.replace("MOVE 1 TO LK-OUT", "MOVE 2 TO LK-OUT"),
        &out_dir,
    );

    let stock = verify_java_with(&out_dir, 2000, &[]);
    assert_eq!(
        verify_status(&stock),
        "status=ok runs=2000",
        "stock fuzzer found the key; the test no longer discriminates"
    );

    // two calls recorded at the module boundary (FUNCTION HEX-OF of LK-PARMS), one with the key
    let recorded = dir.join("recorded.txt");
    // "ABCD0" and "XQ7Z0"
    fs::write(&recorded, "LGREC:4142434430|\nLGREC:5851375A30|\n").unwrap();
    let caught = verify_java_with(&out_dir, 2000, &["--recorded", recorded.to_str().unwrap()]);
    assert!(
        verify_status(&caught).starts_with("status=mismatch"),
        "--recorded missed the mutant: {}",
        verify_status(&caught)
    );

    // the same value as reference data for the field group at offset 0, width 4
    let domain = dir.join("domain.txt");
    fs::write(&domain, "# LK-CODE: code catalogue\n0:4\tABCD|XQ7Z\n").unwrap();
    let caught = verify_java_with(&out_dir, 2000, &["--domain", domain.to_str().unwrap()]);
    assert!(
        verify_status(&caught).starts_with("status=mismatch"),
        "--domain missed the mutant: {}",
        verify_status(&caught)
    );

    // malformed contract inputs are errors, not silently ignored
    let bad = dir.join("bad.txt");
    fs::write(&bad, "LGREC:XYZ|\n").unwrap();
    let rejected = verify_java_with(&out_dir, 10, &["--recorded", bad.to_str().unwrap()]);
    assert!(!rejected.status.success());
    assert!(verify_status(&rejected).starts_with("status=error contract --recorded"));
    fs::write(&bad, "0:4\tABC\n").unwrap();
    let rejected = verify_java_with(&out_dir, 10, &["--domain", bad.to_str().unwrap()]);
    assert!(!rejected.status.success());
    assert!(verify_status(&rejected).contains("is not 4 bytes"));
}

#[test]
fn sequence_mode_keeps_one_run_unit_and_sees_java_field_state() {
    let dir = temp_dir("contract-sequence");
    let program = dir.join("SECRET.cbl");
    fs::write(&program, SECRET_COBOL).unwrap();
    let out_dir = dir.join("out");
    assert_success(&translate(&program, &out_dir), "translate failed");
    // delegates to the oracle but keeps a Java field and corrupts output from the second call on
    let leaky = "public class CandidateProgram implements ProgramContract {\n  private int calls;\n  @Override public void execute(ProgramContext ctx) {\n    new Stage0Program().execute(ctx);\n    if (++calls > 1) { byte[] p = ctx.linkage.get(\"LK-PARMS\"); p[4] = (byte) (p[4] ^ 1); }\n  }\n}\n";
    fs::write(out_dir.join("CandidateProgram.java"), leaky).unwrap();
    assert_eq!(
        verify_status(&verify_java_with(&out_dir, 500, &[])),
        "status=ok runs=500"
    );
    assert_eq!(
        verify_status(&verify_java_with(&out_dir, 500, &["--sequence", "4"])),
        "status=mismatch run=0 seed=1 call=1"
    );
    let valid = leaky.replace("if (++calls > 1) {", "if (++calls < 0) {");
    fs::write(out_dir.join("CandidateProgram.java"), valid).unwrap();
    assert_eq!(
        verify_status(&verify_java_with(&out_dir, 500, &["--sequence", "4"])),
        "status=ok runs=500"
    );
}

const CALLER_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. CALLER.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-ARGS.
           05  WS-IN        PIC 9(4).
           05  WS-OUT       PIC 9(5).
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-IN        PIC 9(4).
           05  LK-OUT       PIC 9(5).
       PROCEDURE DIVISION USING LK-PARMS.
           MOVE LK-IN TO WS-IN
           MOVE 0 TO WS-OUT
           CALL 'DOUBLER' USING WS-ARGS
           MOVE WS-OUT TO LK-OUT
           GOBACK.
"#;

const DOUBLER_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. DOUBLER.
       DATA DIVISION.
       LINKAGE SECTION.
       01  DP.
           05  DP-IN        PIC 9(4).
           05  DP-OUT       PIC 9(5).
       PROCEDURE DIVISION USING DP.
           COMPUTE DP-OUT = DP-IN * 2
           GOBACK.
"#;

#[test]
fn callee_option_couples_a_call_to_the_callee_translation() {
    let dir = temp_dir("contract-callee");
    let caller = dir.join("CALLER.cbl");
    fs::write(&caller, CALLER_COBOL).unwrap();
    let out_dir = dir.join("out");
    assert_success(&translate(&caller, &out_dir), "translate failed");
    let doubler = dir.join("DOUBLER.cbl");
    fs::write(&doubler, DOUBLER_COBOL).unwrap();
    let doubler_dir = dir.join("doubler");
    assert_success(
        &translate(&doubler, &doubler_dir),
        "callee translate failed",
    );
    // computes the doubling itself: equivalent to the caller only if CALL 'DOUBLER' really doubles
    let candidate = CALLER_COBOL.replace("MOVE WS-OUT TO LK-OUT", "COMPUTE LK-OUT = WS-IN * 2");
    install_translated_candidate(&dir, "CALLERM", &candidate, &out_dir);

    let mocked = verify_java_with(&out_dir, 500, &[]);
    assert!(
        verify_status(&mocked).starts_with("status=mismatch"),
        "the mocked CALL should not double"
    );
    let callee = doubler_dir.to_str().unwrap();
    let coupled = verify_java_with(&out_dir, 500, &["--callee", callee]);
    assert_eq!(verify_status(&coupled), "status=ok runs=500");
    // the callee's context lives for the run unit, and a sequence shares one HostEnv per side
    let sequential = verify_java_with(&out_dir, 200, &["--callee", callee, "--sequence", "3"]);
    assert_eq!(verify_status(&sequential), "status=ok runs=200");
    assert!(out_dir.join("callees/LegibleCallee_DOUBLER.java").is_file());

    let missing = verify_java_with(
        &out_dir,
        10,
        &["--callee", dir.join("nowhere").to_str().unwrap()],
    );
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("--callee"));
}

const MULTI_CALLER_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. MULTICLR.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01  WS-ARGS.
           05  WS-IN        PIC 9(4).
           05  WS-OUT       PIC 9(5).
       LINKAGE SECTION.
       01  LK-PARMS.
           05  LK-IN        PIC 9(4).
           05  LK-OUT       PIC 9(5).
       PROCEDURE DIVISION USING LK-PARMS.
           MOVE LK-IN TO WS-IN
           MOVE 0 TO WS-OUT
           CALL 'DOUBLER' USING WS-ARGS
           MOVE WS-OUT TO WS-IN
           CALL 'PLUS3' USING WS-ARGS
           MOVE WS-OUT TO LK-OUT
           GOBACK.
"#;

const PLUS3_COBOL: &str = r#"       IDENTIFICATION DIVISION.
       PROGRAM-ID. PLUS3.
       DATA DIVISION.
       LINKAGE SECTION.
       01  PP.
           05  PP-IN        PIC 9(4).
           05  PP-OUT       PIC 9(5).
       PROCEDURE DIVISION USING PP.
           COMPUTE PP-OUT = PP-IN + 3
           GOBACK.
"#;

#[test]
fn repeated_callee_options_couple_multiple_callees_in_one_run_unit() {
    let dir = temp_dir("contract-multi-callee");
    let caller = dir.join("MULTICLR.cbl");
    fs::write(&caller, MULTI_CALLER_COBOL).unwrap();
    let out_dir = dir.join("out");
    assert_success(&translate(&caller, &out_dir), "translate failed");

    let doubler = dir.join("DOUBLER.cbl");
    fs::write(&doubler, DOUBLER_COBOL).unwrap();
    let doubler_dir = dir.join("doubler");
    assert_success(
        &translate(&doubler, &doubler_dir),
        "doubler translate failed",
    );
    let plus3 = dir.join("PLUS3.cbl");
    fs::write(&plus3, PLUS3_COBOL).unwrap();
    let plus3_dir = dir.join("plus3");
    assert_success(&translate(&plus3, &plus3_dir), "plus3 translate failed");

    let inlined = MULTI_CALLER_COBOL.replace(
        "MOVE WS-OUT TO LK-OUT",
        "COMPUTE WS-IN = LK-IN * 2\n           ADD 3 TO WS-IN\n           MOVE WS-IN TO LK-OUT",
    );
    assert_ne!(inlined, MULTI_CALLER_COBOL);
    install_translated_candidate(&dir, "MULTICLRM", &inlined, &out_dir);

    let doubler_only =
        verify_java_with(&out_dir, 200, &["--callee", doubler_dir.to_str().unwrap()]);
    assert!(
        verify_status(&doubler_only).starts_with("status=mismatch"),
        "coupling only the first callee unexpectedly passed"
    );
    let both = verify_java_with(
        &out_dir,
        200,
        &[
            "--callee",
            doubler_dir.to_str().unwrap(),
            "--callee",
            plus3_dir.to_str().unwrap(),
        ],
    );
    assert_eq!(verify_status(&both), "status=ok runs=200");
    assert!(out_dir.join("callees/LegibleCallee_DOUBLER.java").is_file());
    assert!(out_dir.join("callees/LegibleCallee_PLUS3.java").is_file());

    let sequential = verify_java_with(
        &out_dir,
        100,
        &[
            "--callee",
            doubler_dir.to_str().unwrap(),
            "--callee",
            plus3_dir.to_str().unwrap(),
            "--sequence",
            "3",
        ],
    );
    assert_eq!(verify_status(&sequential), "status=ok runs=100");
}

#[test]
fn verify_java_and_run_bounded_kill_infinite_loops_without_orphan_processes() {
    let dir = temp_dir("bounded-timeout");
    let src = dir.join("SPIN.cbl");
    fs::write(
        &src,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. SPIN.\n",
            "       LINKAGE SECTION.\n",
            "       01  LK-X PIC X.\n",
            "       PROCEDURE DIVISION USING LK-X.\n",
            "           GOBACK.\n",
        ),
    )
    .unwrap();
    let out_dir = dir.join("out");
    assert_success(&translate(&src, &out_dir), "translate SPIN failed");
    fs::write(
        out_dir.join("CandidateProgram.java"),
        r#"public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    long x = 1;
    while (x != 0) { x = (x + 2) | 1; }
  }
}
"#,
    )
    .unwrap();

    let started = std::time::Instant::now();
    let timed_out = verify_java_with(&out_dir, 10, &["--timeout-ms", "1500"]);
    assert_eq!(timed_out.status.code(), Some(124));
    assert!(
        started.elapsed().as_secs() < 15,
        "verify-java timeout took too long: {:?}",
        started.elapsed()
    );
    assert!(
        String::from_utf8_lossy(&timed_out.stdout)
            .contains("verify-java status=timeout phase=java"),
        "stdout: {}",
        String::from_utf8_lossy(&timed_out.stdout)
    );

    let pid_file = dir.join("child.pid");
    let bounded = repo_root().join("bench/compositional/run-bounded.pl");
    let started_pl = std::time::Instant::now();
    let res = run({
        let mut cmd = Command::new("perl");
        cmd.arg(&bounded).arg("1").arg("sh").arg("-c").arg(format!(
            "perl -e '1 while 1' & echo $! > \"{}\"; wait",
            pid_file.display()
        ));
        cmd
    });
    assert_eq!(res.status.code(), Some(124));
    assert!(started_pl.elapsed().as_secs() < 10);
    let child_pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let alive = Command::new("kill")
        .args(["-0", &child_pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(
        !alive,
        "grandchild process {child_pid} survived run-bounded.pl"
    );
}
