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
