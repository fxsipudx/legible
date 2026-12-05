use legible::{emit, parse, select, source};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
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
fn call_literal_targets_preserve_case_in_text_and_jsonl() {
    let dir = temp_dir("call-target-case");
    let program_path = dir.join("CALLCASE.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. CALLCASE.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-TARGET        PIC X(08).\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           CALL \"lower_name\"\n",
            "           CALL \"MixedCase\"\n",
            "           CALL WS-TARGET\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let text = emit::emit_text(&program);
    assert!(text.contains("target=lower_name"));
    assert!(text.contains("target=MixedCase"));
    assert!(text.contains("target=variable:WS-TARGET"));

    let jsonl = emit::emit_jsonl(&program);
    assert!(jsonl.contains("\"target\":\"lower_name\""));
    assert!(jsonl.contains("\"target\":\"MixedCase\""));
    assert!(jsonl.contains("\"target\":\"variable:WS-TARGET\""));
}

#[test]
fn performed_goto_inside_active_range_does_not_create_entry_fallthrough() {
    let dir = temp_dir("performed-goto-inside-range");
    let program_path = dir.join("GOTOIN.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. GOTOIN.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM A-SEC\n",
            "           EXIT PROGRAM.\n",
            "       B-SEC SECTION.\n",
            "       B-PAR.\n",
            "           EXIT.\n",
            "       A-SEC SECTION.\n",
            "           GO TO B-PAR.\n",
            "       A-EXT.\n",
            "           EXIT.\n",
            "       Z-SEC SECTION.\n",
            "       Z-PAR.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let reach = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .reach_label()
    };
    assert_eq!(reach("MAIN"), "entry");
    assert_eq!(reach("B-SEC"), "none");
    assert_eq!(reach("B-PAR"), "performed");
    assert_eq!(reach("A-SEC"), "performed");
    assert_eq!(reach("A-EXT"), "performed");
    assert_eq!(reach("Z-SEC"), "none");
    assert_eq!(reach("Z-PAR"), "none");
}

#[test]
fn later_perform_thru_can_enlarge_the_active_range_before_goto_resolution() {
    let dir = temp_dir("performed-goto-enlarged-range");
    let program_path = dir.join("GOTOFIX.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. GOTOFIX.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM A-SEC\n",
            "           PERFORM B-SEC\n",
            "           EXIT PROGRAM.\n",
            "       A-SEC SECTION.\n",
            "           GO TO X-PAR.\n",
            "       A-EXT.\n",
            "           EXIT.\n",
            "       B-SEC SECTION.\n",
            "           PERFORM A-SEC THRU X-END\n",
            "       B-EXT.\n",
            "           EXIT.\n",
            "       X-SEC SECTION.\n",
            "       X-PAR.\n",
            "           EXIT.\n",
            "       X-END.\n",
            "           EXIT.\n",
            "       Z-SEC SECTION.\n",
            "       Z-PAR.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let reach = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .reach_label()
    };
    assert_eq!(reach("X-PAR"), "performed");
    assert_eq!(reach("X-END"), "performed");
    assert_eq!(reach("Z-SEC"), "none");
    assert_eq!(reach("Z-PAR"), "none");
}

#[test]
fn performed_goto_after_active_range_keeps_entry_fallthrough() {
    let dir = temp_dir("performed-goto-after-range");
    let program_path = dir.join("GOTOOUT.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. GOTOOUT.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM A-SEC\n",
            "           EXIT PROGRAM.\n",
            "       A-SEC SECTION.\n",
            "           GO TO C-PAR.\n",
            "       A-EXT.\n",
            "           EXIT.\n",
            "       C-SEC SECTION.\n",
            "       C-PAR.\n",
            "           EXIT.\n",
            "       Z-SEC SECTION.\n",
            "       Z-PAR.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let reach = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .reach_label()
    };
    assert_eq!(reach("A-SEC"), "performed");
    assert_eq!(reach("A-EXT"), "performed");
    assert_eq!(reach("C-PAR"), "entry");
    assert_eq!(reach("Z-SEC"), "entry");
    assert_eq!(reach("Z-PAR"), "entry");
}

#[test]
fn entry_fallthrough_without_perform_reaches_following_procedures() {
    let dir = temp_dir("entry-fallthrough");
    let program_path = dir.join("FALLTHRU.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. FALLTHRU.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           DISPLAY \"start\".\n",
            "       NEXT-SEC SECTION.\n",
            "       NEXT-PAR.\n",
            "           EXIT.\n",
            "       LAST-SEC SECTION.\n",
            "       LAST-PAR.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let reach = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
            .reach_label()
    };
    assert_eq!(reach("MAIN"), "entry");
    assert_eq!(reach("NEXT-SEC"), "entry");
    assert_eq!(reach("NEXT-PAR"), "entry");
    assert_eq!(reach("LAST-SEC"), "entry");
    assert_eq!(reach("LAST-PAR"), "entry");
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

fn select_vec(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

#[test]
fn multi_select_shares_meta_file_table_and_stats_in_query_order() {
    let dir = temp_dir("multi-select");
    let copy_dir = dir.join("copy");
    fs::create_dir_all(&copy_dir).unwrap();
    fs::write(
        &copy_dir.join("PROCPART"),
        concat!(
            "       PART-A SECTION.\n",
            "           MOVE WS-A TO WS-B\n",
            "           CALL \"EXTPGM\"\n",
            "           GO TO PART-A-EXT.\n",
            "       PART-A-EXT.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();
    let program_path = dir.join("TEST9.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST9.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-A             PIC X(01).\n",
            "       01  WS-B             PIC X(01).\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM PART-A\n",
            "           EXIT PROGRAM.\n",
            "           COPY PROCPART.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[copy_dir], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let selections = select_vec(&["summary", "proc:PART-A", "copies"]);
    let selected = select::emit_text_selections(&program, &selections, false).unwrap();

    assert_eq!(
        selected
            .lines()
            .filter(|line| line.starts_with("meta "))
            .count(),
        1
    );
    assert_eq!(
        selected
            .lines()
            .filter(|line| line.starts_with("file "))
            .count(),
        2
    );
    assert_eq!(
        selected
            .lines()
            .filter(|line| line.starts_with("query "))
            .count(),
        3
    );
    assert_eq!(
        selected
            .lines()
            .filter(|line| line.starts_with("stats "))
            .count(),
        1
    );
    assert!(selected
        .lines()
        .last()
        .is_some_and(|line| line.starts_with("stats ")));

    let summary_pos = selected.find("query select=summary").unwrap();
    let proc_pos = selected.find("query select=proc:PART-A matches=1").unwrap();
    let copies_pos = selected.find("query select=copies").unwrap();
    assert!(summary_pos < proc_pos && proc_pos < copies_pos);
    assert!(selected[..summary_pos].contains("meta format=legible/1"));
    assert!(selected[..summary_pos].contains("file id=2"));
    assert!(!selected[summary_pos..].contains("file id="));

    assert_eq!(
        selected
            .lines()
            .filter(|line| line.starts_with("proc file=2 name=PART-A "))
            .count(),
        2
    );
    assert!(selected.contains("edge file=1 kind=perform from=MAIN to=PART-A"));
    assert!(selected.contains("copy file=1"));
    assert!(selected.contains("path_file=2"));

    let jsonl = select::emit_jsonl_selections(&program, &selections, false).unwrap();
    assert!(jsonl
        .lines()
        .all(|line| line.starts_with('{') && line.ends_with('}')));
    assert_eq!(
        jsonl
            .lines()
            .filter(|line| line.contains("\"type\":\"meta\""))
            .count(),
        1
    );
    assert_eq!(
        jsonl
            .lines()
            .filter(|line| line.contains("\"type\":\"query\""))
            .count(),
        3
    );
    assert_eq!(
        jsonl
            .lines()
            .filter(|line| line.contains("\"type\":\"file\""))
            .count(),
        2
    );
    assert_eq!(
        jsonl
            .lines()
            .filter(|line| line.contains("\"type\":\"stats\""))
            .count(),
        1
    );
    let json_summary = jsonl.find("\"select\":\"summary\"").unwrap();
    let json_proc = jsonl.find("\"select\":\"proc:PART-A\"").unwrap();
    let json_copies = jsonl.find("\"select\":\"copies\"").unwrap();
    assert!(json_summary < json_proc && json_proc < json_copies);
    assert!(jsonl.contains("\"type\":\"proc\",\"file\":2,\"name\":\"PART-A\""));
    assert!(jsonl.contains("\"type\":\"copy\",\"file\":1"));
    assert!(jsonl.contains("\"path_file\":2"));
}

#[test]
fn evidence_adds_source_text_to_edges_calls_flows_and_copies() {
    let dir = temp_dir("select-evidence");
    let copy_dir = dir.join("copy");
    fs::create_dir_all(&copy_dir).unwrap();
    fs::write(
        &copy_dir.join("PROCPART"),
        concat!(
            "       PART-A SECTION.\n",
            "           MOVE WS-A TO WS-B\n",
            "           CALL \"EXTPGM\"\n",
            "           GO TO PART-A-EXT.\n",
            "       PART-A-EXT.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();
    let program_path = dir.join("TEST10.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST10.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-A             PIC X(01).\n",
            "       01  WS-B             PIC X(01).\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           PERFORM PART-A\n",
            "           EXIT PROGRAM.\n",
            "           COPY PROCPART.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[copy_dir], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let selections = select_vec(&["proc:PART-A", "copies"]);
    let selected = select::emit_text_selections(&program, &selections, true).unwrap();

    assert!(selected.contains(
        "edge file=1 kind=perform from=MAIN to=PART-A qualifier=- line=9 resolution=resolved text=\"PERFORM PART-A\""
    ));
    assert!(selected.contains(
        "edge file=2 kind=goto from=PART-A to=PART-A-EXT qualifier=- line=4 resolution=resolved text=\"GO TO PART-A-EXT.\""
    ));
    assert!(selected.contains("target=EXTPGM line=3 text=\"CALL \\\"EXTPGM\\\"\""));
    assert!(selected.contains("op=MOVE line=2 read=WS-A write=WS-B text=\"MOVE WS-A TO WS-B\""));
    assert!(selected
        .contains("name=PROCPART status=resolved path_file=2 depth=0 text=\"COPY PROCPART.\""));

    let without_evidence = select::emit_text_selections(&program, &selections, false).unwrap();
    assert!(!without_evidence.contains(" text="));

    let jsonl = select::emit_jsonl_selections(&program, &selections, true).unwrap();
    assert!(jsonl.contains("\"text\":\"PERFORM PART-A\""));
    assert!(jsonl.contains("\"text\":\"CALL \\\"EXTPGM\\\"\""));
    assert!(jsonl.contains("\"text\":\"MOVE WS-A TO WS-B\""));
    assert!(jsonl.contains("\"text\":\"COPY PROCPART.\""));
}

#[test]
fn cli_rejects_evidence_without_select_and_invalid_queries() {
    let dir = temp_dir("select-cli-validation");
    let program_path = dir.join("TEST11.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. TEST11.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();
    let binary = env!("CARGO_BIN_EXE_legible");

    let evidence_only = Command::new(binary)
        .arg(&program_path)
        .arg("--evidence")
        .output()
        .unwrap();
    assert_eq!(evidence_only.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&evidence_only.stderr)
        .contains("--evidence is only valid together with --select"));

    let invalid = Command::new(binary)
        .arg(&program_path)
        .arg("--select")
        .arg("summary")
        .arg("--select")
        .arg("not-a-query")
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("not-a-query"));
    assert!(invalid.stdout.is_empty());
}

#[test]
fn fixed_euc_jp_evidence_uses_byte_columns_and_omits_sequence_area() {
    let dir = temp_dir("euc-jp-evidence-columns");
    let program_path = dir.join("EVIDJPN.CBL");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"       IDENTIFICATION DIVISION.\n");
    bytes.extend_from_slice(b"       PROGRAM-ID. EVIDJPN.\n");
    bytes.extend_from_slice(b"       DATA DIVISION.\n");
    bytes.extend_from_slice(b"       WORKING-STORAGE SECTION.\n");
    bytes.extend_from_slice(b"       01  WS-A             PIC X(10).\n");
    bytes.extend_from_slice(b"       PROCEDURE DIVISION.\n");
    bytes.extend_from_slice(b"       MAIN SECTION.\n");
    let mut move_line = b"       ".to_vec();
    move_line.extend_from_slice(b"    MOVE    \"");
    move_line.extend_from_slice(&[198, 252, 203, 220, 184, 236]);
    move_line.extend_from_slice(b"\" TO WS-A");
    while move_line.len() < 72 {
        move_line.push(b' ');
    }
    move_line.extend_from_slice(b"00998877");
    bytes.extend_from_slice(&move_line);
    bytes.extend_from_slice(b"\n           EXIT PROGRAM.\n");
    fs::write(&program_path, bytes).unwrap();

    let binary = env!("CARGO_BIN_EXE_legible");
    let output = Command::new(binary)
        .arg(&program_path)
        .arg("--evidence")
        .arg("--select")
        .arg("flow:WS-A")
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("text=\"MOVE"));
    assert!(stdout.contains("日本語"));
    assert!(!stdout.contains("00998877"));
}

#[test]
fn goto_depending_marks_all_targets_and_preserves_fallthrough() {
    let dir = temp_dir("goto-depending");
    let program_path = dir.join("GODEP.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. GODEP.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-IDX           PIC 9.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           GO TO P1 P2 DEPENDING ON WS-IDX.\n",
            "       AFTER-GO SECTION.\n",
            "           EXIT.\n",
            "       P1 SECTION.\n",
            "           EXIT.\n",
            "       P2 SECTION.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let node = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
    };
    let main = node("MAIN");
    assert!(!main.unconditional_goto);
    assert_eq!(
        main.refs
            .iter()
            .filter(|reference| reference.kind == legible::model::RefKind::Goto)
            .map(|reference| reference.target.as_str())
            .collect::<Vec<_>>(),
        vec!["P1", "P2"]
    );
    assert_ne!(node("P1").reach_label(), "none");
    assert_ne!(node("P2").reach_label(), "none");
    assert_eq!(node("AFTER-GO").reach_label(), "entry");
}

#[test]
fn exec_sql_is_opaque_and_does_not_close_enclosing_if() {
    let dir = temp_dir("exec-sql-opaque");
    let program_path = dir.join("EXECSQL.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. EXECSQL.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-A           PIC X.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           IF WS-A = \"Y\"\n",
            "               EXEC SQL\n",
            "                   SELECT * FROM SOME_TABLE.\n",
            "                   READ INPUT-FILE\n",
            "                   PERFORM FAKE-PARA\n",
            "               END-EXEC\n",
            "               GOBACK\n",
            "           END-IF.\n",
            "       AFTER-MAIN SECTION.\n",
            "           EXIT PROGRAM.\n",
            "       FAKE-PARA SECTION.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let main = program
        .procedures
        .iter()
        .find(|node| node.name == "MAIN")
        .unwrap();
    assert_eq!(
        program
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.kind == "exec-sql-opaque")
            .count(),
        1
    );
    assert!(main
        .refs
        .iter()
        .all(|reference| reference.target != "FAKE-PARA"));
    assert!(main.flows.iter().all(|flow| flow.op != "READ"));
    assert!(main.terminal.is_none());
    let after = program
        .procedures
        .iter()
        .find(|node| node.name == "AFTER-MAIN")
        .unwrap();
    assert_eq!(after.reach_label(), "entry");
    let fake = program
        .procedures
        .iter()
        .find(|node| node.name == "FAKE-PARA")
        .unwrap();
    assert_eq!(fake.reach_label(), "none");
}

#[test]
fn exec_cics_link_and_xctl_create_calls_and_terminal_edges() {
    let dir = temp_dir("exec-cics-link-xctl");
    let program_path = dir.join("CICSXCTL.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. CICSXCTL.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "       01  WS-PGM          PIC X(8).\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXEC CICS LINK PROGRAM('SUBPGM') END-EXEC.\n",
            "           EXEC CICS XCTL PROGRAM(WS-PGM) END-EXEC.\n",
            "       DEAD-SEC SECTION.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let main = program
        .procedures
        .iter()
        .find(|node| node.name == "MAIN")
        .unwrap();
    assert!(main.calls.iter().any(|call| call.target == "SUBPGM"));
    assert!(main
        .calls
        .iter()
        .any(|call| call.target == "variable:WS-PGM"));
    assert_eq!(main.terminal.as_deref(), Some("cics-xctl"));
    let dead = program
        .procedures
        .iter()
        .find(|node| node.name == "DEAD-SEC")
        .unwrap();
    assert_eq!(dead.reach_label(), "none");
}

#[test]
fn exec_cics_handle_condition_and_return_control_reachability() {
    let dir = temp_dir("exec-cics-handle-return");
    let program_path = dir.join("CICSHNDL.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. CICSHNDL.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXEC CICS HANDLE CONDITION ERROR(ERR-SEC)\n",
            "               NOTFND(NF-SEC) END-EXEC.\n",
            "           EXEC CICS RETURN TRANSID('TRN1') END-EXEC.\n",
            "       DEAD-SEC SECTION.\n",
            "           EXIT.\n",
            "       ERR-SEC SECTION.\n",
            "           EXIT.\n",
            "       NF-SEC SECTION.\n",
            "           EXIT.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[], "fixed").unwrap();
    let program = parse::analyze(expanded, program_path);
    let node = |name: &str| {
        program
            .procedures
            .iter()
            .find(|node| node.name == name)
            .unwrap()
    };
    assert_eq!(node("MAIN").terminal.as_deref(), Some("cics-return"));
    assert_ne!(node("ERR-SEC").reach_label(), "none");
    assert_ne!(node("NF-SEC").reach_label(), "none");
    assert_eq!(node("DEAD-SEC").reach_label(), "none");
    let goto_targets = node("MAIN")
        .refs
        .iter()
        .filter(|reference| reference.kind == legible::model::RefKind::Goto)
        .map(|reference| reference.target.as_str())
        .collect::<Vec<_>>();
    assert_eq!(goto_targets, vec!["ERR-SEC", "NF-SEC"]);
}

#[test]
fn undelimited_copy_replacing_uses_identifier_boundaries_outside_literals() {
    let dir = temp_dir("copy-replacing-undelimited");
    let copy_dir = dir.join("copy");
    fs::create_dir_all(&copy_dir).unwrap();
    fs::write(
        copy_dir.join("BOOK"),
        concat!(
            "       01  OLD-NAME          PIC X(08).\n",
            "       01  MY-OLD-NAME       PIC X(08).\n",
            "       01  LIT-NAME          PIC X(08) VALUE \"OLD-NAME\".\n",
        ),
    )
    .unwrap();
    let program_path = dir.join("COPYREP.CBL");
    fs::write(
        &program_path,
        concat!(
            "       IDENTIFICATION DIVISION.\n",
            "       PROGRAM-ID. COPYREP.\n",
            "       DATA DIVISION.\n",
            "       WORKING-STORAGE SECTION.\n",
            "           COPY BOOK REPLACING OLD-NAME BY NEW-NAME.\n",
            "       PROCEDURE DIVISION.\n",
            "       MAIN SECTION.\n",
            "           EXIT PROGRAM.\n",
        ),
    )
    .unwrap();

    let expanded = source::expand_source(&program_path, &[copy_dir], "fixed").unwrap();
    let expanded_text = expanded
        .lines
        .iter()
        .map(|line| line.text.as_ref())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(expanded_text.contains("01  NEW-NAME"));
    assert!(expanded_text.contains("01  MY-OLD-NAME"));
    assert!(expanded_text.contains("VALUE \"OLD-NAME\""));

    let program = parse::analyze(expanded, program_path);
    assert!(program
        .data_items
        .iter()
        .any(|item| item.name == "NEW-NAME"));
    assert!(program
        .data_items
        .iter()
        .any(|item| item.name == "MY-OLD-NAME"));
    assert!(!program
        .data_items
        .iter()
        .any(|item| item.name == "MY-NEW-NAME"));
}
