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
        "0002000c0000300c0000666c303030363647ffec0000666c2030303030303830303030",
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
        "TRACE:READ:INFILE:20322048\n",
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
        stage0.contains(")).compareTo(CobolRuntime.readDisplayDecimal") && stage0.contains(") < 0"),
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
