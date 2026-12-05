use legible::{emit, parse, select, source};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("legible-{name}-{unique}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn expands_copies_and_marks_commented_out_code_unreachable() {
    let dir = temp_dir("copy-reachability");
    let copy_dir = dir.join("copy");
    fs::create_dir_all(&copy_dir).unwrap();
    fs::write(
        &copy_dir.join("CONST"),
        "       01  WS-B             PIC X(01).\n",
    )
    .unwrap();
    let program_path = dir.join("TEST1.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST1.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-A             PIC X(01).\n",
            "           COPY CONST.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM PART-A\n",
            "      *    PERFORM DEAD\n",
            "           EXIT PROGRAM.\n",
            "       PART-A SECTION.\n",
            "           MOVE WS-A TO WS-B\n",
            "           GO TO PART-A-EXT.\n",
            "       PART-A-EXT.\n",
            "           EXIT.\n",
            "       DEAD SECTION.\n",
            "           DISPLAY \"dead\".\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[copy_dir], "auto").unwrap();
    let program = parse::analyze(expanded, program_path);
    assert_eq!(program.program_id, "TEST1");
    assert!(program.data_items.iter().any(|item| item.name == "WS-B"));
    assert_eq!(program.copies.len(), 1);
    assert_eq!(program.copies[0].status, "resolved");

    let reach = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .reach_label()
    };
    assert_eq!(reach("MAIN"), "entry");
    assert_eq!(reach("PART-A"), "performed");
    assert_eq!(reach("PART-A-EXT"), "performed");
    assert_eq!(reach("DEAD"), "none");
    assert!(program
        .diagnostics
        .iter()
        .all(|diag| diag.kind != "unresolved-perform"));
}

#[test]
fn reports_unresolved_copybooks_without_inventing_structure() {
    let dir = temp_dir("missing-copy");
    let program_path = dir.join("TEST2.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST2.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "           COPY MISSING-BOOK.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    assert_eq!(program.copies[0].status, "unresolved");
    assert!(program
        .diagnostics
        .iter()
        .any(|diag| diag.kind == "unresolved-copy"));
}

#[test]
fn resolves_qualified_duplicate_paragraphs_to_the_requested_section() {
    let dir = temp_dir("qualified-duplicates");
    let program_path = dir.join("TEST3.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST3.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM CLEANUP IN SECOND-SEC\n",
            "           EXIT PROGRAM.\n",
            "       FIRST-SEC SECTION.\n",
            "       CLEANUP.\n",
            "           EXIT.\n",
            "       SECOND-SEC SECTION.\n",
            "       CLEANUP.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let reference = program
        .procedures
        .iter()
        .find(|node| node.name == "MAIN")
        .and_then(|node| node.refs.first())
        .unwrap();
    assert_eq!(reference.target, "CLEANUP");
    assert_eq!(reference.qualifier.as_deref(), Some("SECOND-SEC"));

    let cleanup_in = |section: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == "CLEANUP" && node.section.as_deref() == Some(section))
            .unwrap()
            .reach_label()
    };
    assert_eq!(cleanup_in("FIRST-SEC"), "none");
    assert_eq!(cleanup_in("SECOND-SEC"), "performed");
    assert!(program
        .diagnostics
        .iter()
        .all(|diag| diag.kind != "ambiguous-procedure-reference"));
}

#[test]
fn select_proc_returns_compact_neighborhood() {
    let dir = temp_dir("select-proc");
    let program_path = dir.join("TEST4.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST4.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-A             PIC X(01).\n",
            "       01  WS-B             PIC X(01).\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM PART-A\n",
            "           EXIT PROGRAM.\n",
            "       PART-A SECTION.\n",
            "           MOVE WS-A TO WS-B\n",
            "           CALL \"EXTPGM\"\n",
            "           GO TO PART-A-EXT.\n",
            "       PART-A-EXT.\n",
            "           EXIT.\n",
            "       DEAD SECTION.\n",
            "           MOVE WS-B TO WS-A.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let selected = select::emit_text_selection(&program, "proc:PART-A").unwrap();

    assert!(selected.contains("query select=proc:PART-A matches=1"));
    assert!(selected.contains("proc file=1 name=PART-A kind=section"));
    assert!(selected.contains("edge file=1 kind=perform from=MAIN to=PART-A"));
    assert!(selected.contains("call file=1 from=PART-A target=EXTPGM"));
    assert!(selected.contains("flow file=1 from=PART-A op=MOVE"));
    assert!(!selected.contains("data file="));
    assert!(!selected.contains("from=DEAD op=MOVE"));

    let callers = select::emit_text_selection(&program, "callers:PART-A").unwrap();
    assert!(callers.contains("edge file=1 kind=perform from=MAIN to=PART-A"));
    let callees = select::emit_text_selection(&program, "callees:MAIN").unwrap();
    assert!(callees.contains("edge file=1 kind=perform from=MAIN to=PART-A"));

    let flows = select::emit_text_selection(&program, "flow:WS-B").unwrap();
    assert!(flows.contains("query-stats matches=2"));
}

#[test]
fn summary_omits_detailed_data_flow_and_edges() {
    let dir = temp_dir("select-summary");
    let program_path = dir.join("TEST5.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST5.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-A             PIC X(01).\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           MOVE WS-A TO WS-A\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let summary = select::emit_text_selection(&program, "summary").unwrap();

    assert!(summary.contains("query select=summary"));
    assert!(summary.contains("copy-summary total=0"));
    assert!(summary.contains("proc file=1 name=MAIN"));
    assert!(summary.contains("stats procedures=1"));
    assert!(!summary.contains("data file="));
    assert!(!summary.contains("edge file="));
    assert!(!summary.contains("flow file="));
}

#[test]
fn emission_is_independent_of_elapsed_time() {
    let dir = temp_dir("deterministic-emission");
    let program_path = dir.join("TEST6.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST6.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let mut program = parse::analyze(expanded, program_path);
    program.elapsed_us = 1;
    let first = emit::emit_text(&program);
    program.elapsed_us = 999_999;
    let second = emit::emit_text(&program);
    assert_eq!(first, second);
}

#[test]
fn select_proc_jsonl_stays_line_oriented() {
    let dir = temp_dir("select-jsonl");
    let program_path = dir.join("TEST7.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST7.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let selected = select::emit_jsonl_selection(&program, "proc:MAIN").unwrap();
    assert!(selected
        .lines()
        .all(|line| line.starts_with('{') && line.ends_with('}')));
    assert!(selected.contains("\"type\":\"query\""));
    assert!(selected.contains("\"type\":\"proc\""));
}

#[test]
fn decodes_euc_jp_literals_without_losing_fixed_columns() {
    let dir = temp_dir("euc-jp");
    let program_path = dir.join("TEST8.CBL");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"       IDENTIFICATION DIVISION.\n");
    bytes.extend_from_slice(b"       PROGRAM-ID. TEST8.\n");
    bytes.extend_from_slice(b"       DATA DIVISION.\n");
    bytes.extend_from_slice(b"       WORKING-STORAGE SECTION.\n");
    bytes.extend_from_slice(b"       01  WS-A             PIC X(10).\n");
    bytes.extend_from_slice(b"       PROCEDURE DIVISION.\n");
    bytes.extend_from_slice(b"       MAIN SECTION.\n");
    bytes.extend_from_slice(b"           MOVE    \"");
    bytes.extend_from_slice(&[198, 252, 203, 220, 184, 236]);
    bytes.extend_from_slice(b"\" TO WS-A\n");
    bytes.extend_from_slice(b"           EXIT PROGRAM.\n");
    fs::write(&program_path, bytes).unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let flow = program.procedures[0]
        .flows
        .iter()
        .find(|flow| flow.op == "MOVE")
        .unwrap();
    assert_eq!(flow.reads[0], "literal:日本語");
}
