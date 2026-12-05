use legible::{parse, source};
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
