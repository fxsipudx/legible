use crate::model::{
    DataItem, Diagnostic, ExpandedSource, ExternalCall, Flow, ProcKind, ProcNode, ProcRef, Program,
    RefKind, SourceFormat, Token, TokenKind,
};
use crate::source::intern_token_str_cached;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

pub fn analyze(mut expanded: ExpandedSource, input_path: PathBuf) -> Program {
    let tokens = std::mem::take(&mut expanded.tokens);
    let token_files = std::mem::take(&mut expanded.token_files);
    let mut diagnostics = expanded.diagnostics.clone();

    let id_pos = find_division(&tokens, "IDENTIFICATION");
    let data_pos = find_division(&tokens, "DATA");
    let proc_pos = find_division(&tokens, "PROCEDURE");
    let program_id = id_pos
        .and_then(|pos| find_program_id(&tokens, pos))
        .unwrap_or_else(|| "UNKNOWN".to_string());
    let is_initial = id_pos.is_some_and(|pos| program_is_initial(&tokens, pos));

    let data_items = parse_data_items(&tokens, &token_files, data_pos, proc_pos);

    let mut procedures = if let Some(proc_pos) = proc_pos {
        parse_procedures(
            &tokens,
            proc_pos,
            expanded.source_format,
            &mut diagnostics,
            &token_files,
        )
    } else {
        diagnostics.push(Diagnostic::warn(
            "missing-procedure-division",
            &input_path.to_string_lossy(),
            0,
            None,
            "no PROCEDURE DIVISION found".to_string(),
        ));
        Vec::new()
    };

    compute_reachability(&mut procedures, &mut diagnostics);

    Program {
        evidence_lines: expanded.evidence_lines,
        program_id,
        is_initial,
        path: input_path,
        source_format: expanded.source_format,
        physical_lines: expanded.physical_lines,
        expanded_lines: expanded.expanded_line_count,
        bytes: expanded.bytes,
        copies: expanded.copies,
        data_items,
        procedures,
        diagnostics,
        elapsed_us: 0,
    }
}

fn token_file<'a>(files: &'a HashMap<u32, Arc<str>>, token: &Token) -> &'a str {
    files[&token.file].as_ref()
}

fn find_division(tokens: &[Token], name: &str) -> Option<usize> {
    tokens
        .windows(2)
        .position(|pair| pair[0].text == name && pair[1].text == "DIVISION")
}

fn find_program_id(tokens: &[Token], id_pos: usize) -> Option<String> {
    for i in id_pos..tokens.len().min(id_pos + 80) {
        if tokens[i].text == "PROGRAM-ID" {
            let mut j = i + 1;
            while j < tokens.len() && tokens[j].text == "." {
                j += 1;
            }
            if j < tokens.len() && matches!(tokens[j].kind, TokenKind::Word | TokenKind::Number) {
                return Some(tokens[j].text.to_string());
            }
        }
    }
    None
}

/// True when the PROGRAM-ID paragraph declares `[IS] INITIAL [PROGRAM]`.
fn program_is_initial(tokens: &[Token], id_pos: usize) -> bool {
    let end = tokens.len().min(id_pos + 80);
    let Some(id) = (id_pos..end).find(|&i| tokens[i].text == "PROGRAM-ID") else {
        return false;
    };
    let mut j = id + 1;
    while j < end && tokens[j].text == "." {
        j += 1;
    }
    // skip the program name, then scan its clauses up to the closing period
    tokens[(j + 1).min(end)..end]
        .iter()
        .take_while(|token| token.text != ".")
        .any(|token| token.text == "INITIAL")
}

fn parse_data_items(
    tokens: &[Token],
    files: &HashMap<u32, Arc<str>>,
    data_pos: Option<usize>,
    proc_pos: Option<usize>,
) -> Vec<DataItem> {
    let Some(data_pos) = data_pos else {
        return Vec::new();
    };
    if proc_pos.is_some_and(|pos| pos <= data_pos) {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut stack: Vec<(u8, crate::model::TokenStr)> = Vec::new();

    let mut line_start = data_pos + 1;
    while line_start < tokens.len() && !tokens[line_start].first_in_line {
        line_start += 1;
    }

    while line_start < tokens.len() {
        let mut line_end = line_start + 1;
        while line_end < tokens.len() && !tokens[line_end].first_in_line {
            line_end += 1;
        }
        if proc_pos.is_some_and(|pos| (line_start..line_end).contains(&pos)) {
            break;
        }

        let line_tokens = &tokens[line_start..line_end];
        if line_tokens.len() >= 2 {
            let level_token = &line_tokens[0];
            if level_token.kind == TokenKind::Number && level_token.first_in_line {
                if let Ok(level_num) = level_token.text.parse::<u8>() {
                    if (1..=49).contains(&level_num) || [66, 77, 78, 88].contains(&level_num) {
                        let name_token = &line_tokens[1];
                        if matches!(name_token.kind, TokenKind::Word | TokenKind::Number)
                            && !matches!(
                                name_token.text.as_str(),
                                "REDEFINES" | "PIC" | "PICTURE" | "VALUE"
                            )
                        {
                            while stack
                                .last()
                                .is_some_and(|(parent_level, _)| *parent_level >= level_num)
                            {
                                stack.pop();
                            }
                            let parent = stack.last().map(|(_, name)| *name);
                            let name = if name_token.text == "FILLER" {
                                intern_token_str_cached(&format!("FILLER@{}", name_token.line))
                            } else {
                                name_token.text
                            };

                            let mut pic = None;
                            for (token_pos, token) in line_tokens.iter().enumerate().skip(2) {
                                if token.text == "PIC" || token.text == "PICTURE" {
                                    let mut parts = Vec::new();
                                    let rest = &line_tokens[token_pos + 1..];
                                    for (k, next) in rest.iter().enumerate() {
                                        // a period glued to further picture characters
                                        // (`9.99-`) is a decimal point, not the end
                                        let glued = rest.get(k + 1).is_some_and(|after| {
                                            after.line == next.line && after.col == next.col + 1
                                        });
                                        if next.text == "." && !glued {
                                            break;
                                        }
                                        parts.push(next.text.as_str());
                                    }
                                    if !parts.is_empty() {
                                        pic = Some(intern_token_str_cached(&parts.concat()));
                                    }
                                    break;
                                }
                            }

                            out.push(DataItem {
                                name: name.clone(),
                                level: level_num,
                                file: token_file(files, name_token).to_string(),
                                line: name_token.line as usize,
                                parent,
                                pic,
                            });
                            if level_num != 88 {
                                stack.push((level_num, name));
                            }
                        }
                    }
                }
            }
        }
        line_start = line_end;
    }
    out
}

fn parse_procedures(
    tokens: &[Token],
    proc_pos: usize,
    format: SourceFormat,
    diagnostics: &mut Vec<Diagnostic>,
    files: &HashMap<u32, Arc<str>>,
) -> Vec<ProcNode> {
    let mut nodes = Vec::new();
    let mut current_section: Option<String> = None;

    for i in proc_pos..tokens.len() {
        let token = &tokens[i];
        if !token.first_in_line || !is_name_token(token) {
            continue;
        }
        if format == SourceFormat::Fixed && token.col > 11 {
            continue;
        }
        if matches!(token.text.as_str(), "PROCEDURE" | "DECLARATIVES" | "END")
            || is_verb(&token.text)
        {
            continue;
        }
        if i + 1 >= tokens.len() {
            continue;
        }

        let kind = if tokens[i + 1].text == "SECTION" {
            Some(ProcKind::Section)
        } else if tokens[i + 1].text == "." {
            Some(ProcKind::Paragraph)
        } else {
            None
        };
        let Some(kind) = kind else { continue };
        if kind == ProcKind::Section && i + 2 < tokens.len() && tokens[i + 2].text != "." {
            continue;
        }

        let name = token.text.to_string();
        if kind == ProcKind::Section {
            current_section = Some(name.clone());
        }
        if has_confusable_numeric_prefix(&name) {
            diagnostics.push(Diagnostic::warn(
                "confusable-procedure-name",
                token_file(files, token),
                token.line as usize,
                Some(name.clone()),
                format!("procedure name {name} has a numeric prefix containing letters that are easy to confuse with digits"),
            ));
        }
        nodes.push(ProcNode {
            name,
            kind,
            file: token_file(files, token).to_string(),
            line: token.line as usize,
            order: 0,
            start_token: i,
            section: if kind == ProcKind::Paragraph {
                current_section.clone()
            } else {
                None
            },
            refs: Vec::new(),
            calls: Vec::new(),
            flows: Vec::new(),
            terminal: None,
            unconditional_goto: false,
            reach: 0,
        });
    }

    for (order, node) in nodes.iter_mut().enumerate() {
        node.order = order;
    }
    scan_procedure_statements(tokens, proc_pos, &mut nodes, diagnostics, files);
    nodes
}

fn scan_procedure_statements(
    tokens: &[Token],
    proc_pos: usize,
    nodes: &mut [ProcNode],
    diagnostics: &mut Vec<Diagnostic>,
    files: &HashMap<u32, Arc<str>>,
) {
    let mut starts = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        starts.insert(node.start_token, index);
    }

    let mut current: Option<usize> = None;
    let mut conditional_depth = 0i32;
    let mut reported_exec_sql = HashSet::new();

    let mut i = proc_pos;
    while i < tokens.len() {
        if let Some(index) = starts.get(&i) {
            current = Some(*index);
            conditional_depth = 0;
        }

        let upper = tokens[i].text.as_str();
        let is_word = tokens[i].kind == TokenKind::Word;
        if is_word && upper == "IF" {
            conditional_depth += 1;
        } else if is_word && upper == "EVALUATE" {
            conditional_depth += 1;
        } else if is_word && (upper == "END-IF" || upper == "END-EVALUATE") {
            conditional_depth = (conditional_depth - 1).max(0);
        }

        let Some(node_index) = current else {
            if tokens[i].kind == TokenKind::Punct && tokens[i].text == "." {
                conditional_depth = 0;
            }
            i += 1;
            continue;
        };

        if is_word {
            if upper == "EXEC" {
                let end_exec = find_end_exec(tokens, i);
                handle_exec_block(
                    tokens,
                    i,
                    end_exec,
                    node_index,
                    conditional_depth,
                    nodes,
                    diagnostics,
                    &mut reported_exec_sql,
                    files,
                );
                i = if end_exec < tokens.len() {
                    end_exec + 1
                } else {
                    tokens.len()
                };
                continue;
            }

            match upper {
                "PERFORM" => {
                    let exit_perform = i > 0 && tokens[i - 1].text == "EXIT";
                    if !exit_perform {
                        if let Some((target, qualifier, thru)) = parse_perform_target(tokens, i) {
                            nodes[node_index].refs.push(ProcRef {
                                kind: if thru.is_some() {
                                    RefKind::PerformThru
                                } else {
                                    RefKind::Perform
                                },
                                target,
                                qualifier,
                                thru_target: thru,
                                file: token_file(files, &tokens[i]).to_string(),
                                line: tokens[i].line as usize,
                            });
                        }
                    }
                }
                "GO" => {
                    if let Some((targets, depending)) = parse_goto_targets(tokens, i) {
                        for (target, qualifier) in targets {
                            nodes[node_index].refs.push(ProcRef {
                                kind: RefKind::Goto,
                                target,
                                qualifier,
                                thru_target: None,
                                file: token_file(files, &tokens[i]).to_string(),
                                line: tokens[i].line as usize,
                            });
                        }
                        if !depending && conditional_depth == 0 {
                            nodes[node_index].unconditional_goto = true;
                        }
                    }
                }
                "CALL" => {
                    if let Some(target) = parse_call_target(tokens, i) {
                        nodes[node_index].calls.push(ExternalCall {
                            target,
                            file: token_file(files, &tokens[i]).to_string(),
                            line: tokens[i].line as usize,
                        });
                    }
                }
                "MOVE" => {
                    if let Some(flow) = parse_move(tokens, i, files) {
                        nodes[node_index].flows.push(flow);
                    }
                }
                "INITIALIZE" => {
                    if let Some(flow) = parse_initialize(tokens, i, files) {
                        nodes[node_index].flows.push(flow);
                    }
                }
                "READ" => {
                    if let Some(target) = adjacent_name(tokens, i + 1) {
                        nodes[node_index].flows.push(Flow {
                            op: "READ".into(),
                            reads: vec![format!("file:{target}")],
                            writes: Vec::new(),
                            file: token_file(files, &tokens[i]).to_string(),
                            line: tokens[i].line as usize,
                        });
                    }
                }
                "WRITE" | "REWRITE" => {
                    if let Some(target) = adjacent_name(tokens, i + 1) {
                        nodes[node_index].flows.push(Flow {
                            op: upper.to_string(),
                            reads: vec![target],
                            writes: vec!["external-file".into()],
                            file: token_file(files, &tokens[i]).to_string(),
                            line: tokens[i].line as usize,
                        });
                    }
                }
                "ALTER" => {
                    diagnostics.push(Diagnostic::warn(
                        "alter-present",
                        token_file(files, &tokens[i]),
                        tokens[i].line as usize,
                        None,
                        "ALTER present; deterministic reachability is conservative around altered GO TO".into(),
                    ));
                }
                _ => {}
            }

            if conditional_depth == 0 {
                if upper == "EXIT" && next_upper(tokens, i) == Some("PROGRAM") {
                    nodes[node_index].terminal = Some("exit-program".into());
                } else if upper == "STOP" && next_upper(tokens, i) == Some("RUN") {
                    nodes[node_index].terminal = Some("stop-run".into());
                } else if upper == "GOBACK" {
                    nodes[node_index].terminal = Some("goback".into());
                }
            }
        }

        if tokens[i].kind == TokenKind::Punct && tokens[i].text == "." {
            conditional_depth = 0;
        }
        i += 1;
    }
}

fn find_end_exec(tokens: &[Token], exec: usize) -> usize {
    tokens
        .iter()
        .enumerate()
        .skip(exec + 1)
        .find(|(_, token)| token.kind == TokenKind::Word && token.text == "END-EXEC")
        .map(|(index, _)| index)
        .unwrap_or(tokens.len())
}

fn handle_exec_block(
    tokens: &[Token],
    exec: usize,
    end_exec: usize,
    node_index: usize,
    conditional_depth: i32,
    nodes: &mut [ProcNode],
    diagnostics: &mut Vec<Diagnostic>,
    reported_exec_sql: &mut HashSet<usize>,
    files: &HashMap<u32, Arc<str>>,
) {
    if exec + 1 >= end_exec {
        return;
    }
    match tokens[exec + 1].text.as_str() {
        "SQL" => {
            if reported_exec_sql.insert(node_index) {
                diagnostics.push(Diagnostic::warn(
                    "exec-sql-opaque",
                    token_file(files, &tokens[exec]),
                    tokens[exec].line as usize,
                    None,
                    "EXEC SQL block treated as opaque in v0".into(),
                ));
            }
        }
        "CICS" => handle_cics_block(
            tokens,
            exec,
            end_exec,
            node_index,
            conditional_depth,
            nodes,
            files,
        ),
        _ => {}
    }
}

fn handle_cics_block(
    tokens: &[Token],
    exec: usize,
    end_exec: usize,
    node_index: usize,
    conditional_depth: i32,
    nodes: &mut [ProcNode],
    files: &HashMap<u32, Arc<str>>,
) {
    if exec + 2 >= end_exec {
        return;
    }
    let cmd = tokens[exec + 2].text.as_str();
    match cmd {
        "LINK" | "XCTL" => {
            if let Some(value) = parenthesized_option(tokens, exec + 3, end_exec, "PROGRAM") {
                if let Some(target) = external_target(value) {
                    nodes[node_index].calls.push(ExternalCall {
                        target,
                        file: token_file(files, &tokens[exec]).to_string(),
                        line: tokens[exec].line as usize,
                    });
                }
            }
            if cmd == "XCTL" && conditional_depth == 0 {
                nodes[node_index].terminal = Some("cics-xctl".into());
            }
        }
        "RETURN" => {
            if conditional_depth == 0 {
                nodes[node_index].terminal = Some("cics-return".into());
            }
        }
        "HANDLE" => {
            if exec + 3 >= end_exec {
                return;
            }
            match tokens[exec + 3].text.as_str() {
                "CONDITION" | "AID" => {
                    let mut scan = exec + 4;
                    while scan + 3 < end_exec {
                        if tokens[scan].kind == TokenKind::Word
                            && tokens[scan + 1].text == "("
                            && is_name_token(&tokens[scan + 2])
                            && tokens[scan + 3].text == ")"
                        {
                            push_exec_goto(
                                nodes,
                                node_index,
                                tokens,
                                exec,
                                &tokens[scan + 2],
                                files,
                            );
                        }
                        scan += 1;
                    }
                }
                "ABEND" => {
                    let mut scan = exec + 4;
                    while scan + 3 < end_exec {
                        if tokens[scan].kind == TokenKind::Word
                            && tokens[scan + 1].text == "("
                            && tokens[scan + 3].text == ")"
                        {
                            let value = &tokens[scan + 2];
                            match tokens[scan].text.as_str() {
                                "LABEL" if is_name_token(value) => {
                                    push_exec_goto(nodes, node_index, tokens, exec, value, files);
                                }
                                "PROGRAM" => {
                                    if let Some(target) = external_target(value) {
                                        nodes[node_index].calls.push(ExternalCall {
                                            target,
                                            file: token_file(files, &tokens[exec]).to_string(),
                                            line: tokens[exec].line as usize,
                                        });
                                    }
                                }
                                _ => {}
                            }
                        }
                        scan += 1;
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}

fn push_exec_goto(
    nodes: &mut [ProcNode],
    node_index: usize,
    tokens: &[Token],
    exec: usize,
    target: &Token,
    files: &HashMap<u32, Arc<str>>,
) {
    nodes[node_index].refs.push(ProcRef {
        kind: RefKind::Goto,
        target: target.text.to_string(),
        qualifier: None,
        thru_target: None,
        file: token_file(files, &tokens[exec]).to_string(),
        line: tokens[exec].line as usize,
    });
}

fn parenthesized_option<'a>(
    tokens: &'a [Token],
    start: usize,
    end: usize,
    option: &str,
) -> Option<&'a Token> {
    let mut scan = start;
    while scan + 3 < end {
        if tokens[scan].kind == TokenKind::Word
            && tokens[scan].text == option
            && tokens[scan + 1].text == "("
            && tokens[scan + 3].text == ")"
        {
            return Some(&tokens[scan + 2]);
        }
        scan += 1;
    }
    None
}

fn external_target(token: &Token) -> Option<String> {
    match token.kind {
        TokenKind::StringLit => Some(token.text.to_string()),
        TokenKind::Word | TokenKind::Number => Some(format!("variable:{}", token.text)),
        TokenKind::Punct => None,
    }
}

fn parse_perform_target(
    tokens: &[Token],
    i: usize,
) -> Option<(String, Option<String>, Option<String>)> {
    let j = i + 1;
    if j >= tokens.len() || !is_name_token(&tokens[j]) {
        return None;
    }
    if matches!(
        tokens[j].text.as_str(),
        "WITH" | "VARYING" | "UNTIL" | "TIMES"
    ) {
        return None;
    }
    if tokens[j].kind == TokenKind::Number && next_upper(tokens, j) == Some("TIMES") {
        return None;
    }
    let target = tokens[j].text.to_string();
    let (qualifier, scan_start) = parse_qualifier(tokens, j + 1);
    let mut thru = None;
    for k in scan_start..tokens.len().min(scan_start + 4) {
        if tokens[k].text == "THRU" || tokens[k].text == "THROUGH" {
            if k + 1 < tokens.len() && is_name_token(&tokens[k + 1]) {
                thru = Some(tokens[k + 1].text.to_string());
            }
            break;
        }
        if tokens[k].text == "." || is_verb(&tokens[k].text) {
            break;
        }
    }
    Some((target, qualifier, thru))
}

fn parse_goto_targets(tokens: &[Token], i: usize) -> Option<(Vec<(String, Option<String>)>, bool)> {
    let mut j = i + 1;
    if j < tokens.len() && tokens[j].text == "TO" {
        j += 1;
    }
    let first = adjacent_name(tokens, j)?;
    let Some(depending) = find_goto_depending(tokens, j + 1) else {
        let (qualifier, _) = parse_qualifier(tokens, j + 1);
        return Some((vec![(first, qualifier)], false));
    };

    let mut targets = Vec::new();
    while j < depending {
        if tokens[j].kind == TokenKind::Punct && tokens[j].text == "," {
            j += 1;
            continue;
        }
        if !is_name_token(&tokens[j]) {
            j += 1;
            continue;
        }
        let target = tokens[j].text.to_string();
        let (qualifier, scan_start) = parse_qualifier(tokens, j + 1);
        targets.push((target, qualifier));
        j = scan_start.min(depending);
    }
    if targets.is_empty() {
        None
    } else {
        Some((targets, true))
    }
}

fn find_goto_depending(tokens: &[Token], start: usize) -> Option<usize> {
    let mut scan = start;
    while scan < tokens.len() && scan < start + 100 {
        if tokens[scan].text == "DEPENDING" {
            return Some(scan);
        }
        if tokens[scan].text == "." || is_verb(&tokens[scan].text) {
            return None;
        }
        scan += 1;
    }
    None
}

fn parse_qualifier(tokens: &[Token], index: usize) -> (Option<String>, usize) {
    if index + 1 < tokens.len()
        && matches!(tokens[index].text.as_str(), "IN" | "OF")
        && is_name_token(&tokens[index + 1])
    {
        (Some(tokens[index + 1].text.to_string()), index + 2)
    } else {
        (None, index)
    }
}

fn parse_call_target(tokens: &[Token], i: usize) -> Option<String> {
    let j = i + 1;
    if j >= tokens.len() {
        return None;
    }
    match tokens[j].kind {
        TokenKind::StringLit => Some(tokens[j].text.to_string()),
        TokenKind::Word | TokenKind::Number => Some(format!("variable:{}", tokens[j].text)),
        TokenKind::Punct => None,
    }
}

fn adjacent_name(tokens: &[Token], j: usize) -> Option<String> {
    if j < tokens.len() && is_name_token(&tokens[j]) {
        Some(tokens[j].text.to_string())
    } else {
        None
    }
}

fn parse_move(tokens: &[Token], i: usize, files: &HashMap<u32, Arc<str>>) -> Option<Flow> {
    let j = i + 1;
    if j >= tokens.len() || tokens[j].text == "." {
        return None;
    }
    let source = operand_name(&tokens[j]);
    let mut found_to = false;
    let mut scan = j + 1;
    while scan < tokens.len() && scan < i + 80 {
        let token = &tokens[scan];
        if token.text == "TO" {
            found_to = true;
            break;
        }
        if token.text == "." || (scan != j + 1 && is_verb(&token.text)) {
            return None;
        }
        scan += 1;
    }
    if !found_to {
        return None;
    }

    let mut writes = Vec::new();
    scan += 1;
    while scan < tokens.len() && scan < i + 100 {
        let token = &tokens[scan];
        if token.text == "." || token.text == "END-MOVE" || is_verb(&token.text) {
            break;
        }
        if token.text == "(" {
            let mut depth = 1;
            scan += 1;
            while scan < tokens.len() && depth > 0 {
                if tokens[scan].text == "(" {
                    depth += 1;
                } else if tokens[scan].text == ")" {
                    depth -= 1;
                }
                scan += 1;
            }
            continue;
        }
        if matches!(token.kind, TokenKind::Word | TokenKind::Number)
            && !matches!(token.text.as_str(), "OF" | "IN" | ",")
        {
            writes.push(token.text.to_string());
        }
        scan += 1;
    }
    if writes.is_empty() {
        return None;
    }
    Some(Flow {
        op: "MOVE".into(),
        reads: vec![source],
        writes,
        file: token_file(files, &tokens[i]).to_string(),
        line: tokens[i].line as usize,
    })
}

fn parse_initialize(tokens: &[Token], i: usize, files: &HashMap<u32, Arc<str>>) -> Option<Flow> {
    let mut writes = Vec::new();
    let mut scan = i + 1;
    while scan < tokens.len() && scan < i + 40 {
        let token = &tokens[scan];
        if token.text == "." || is_verb(&token.text) {
            break;
        }
        if matches!(token.kind, TokenKind::Word | TokenKind::Number)
            && !matches!(
                token.text.as_str(),
                "REPLACING" | "ALPHABETIC" | "ALPHANUMERIC" | "NUMERIC" | "DATA"
            )
        {
            writes.push(token.text.to_string());
        }
        scan += 1;
    }
    if writes.is_empty() {
        None
    } else {
        Some(Flow {
            op: "INITIALIZE".into(),
            reads: Vec::new(),
            writes,
            file: token_file(files, &tokens[i]).to_string(),
            line: tokens[i].line as usize,
        })
    }
}

fn operand_name(token: &Token) -> String {
    match token.kind {
        TokenKind::StringLit => format!("literal:{}", token.text),
        TokenKind::Number => format!("literal:{}", token.text),
        TokenKind::Word => {
            if is_figurative_constant(&token.text) {
                format!("constant:{}", token.text)
            } else {
                token.text.to_string()
            }
        }
        TokenKind::Punct => token.text.to_string(),
    }
}

fn is_figurative_constant(value: &str) -> bool {
    matches!(
        value,
        "SPACE"
            | "SPACES"
            | "ZERO"
            | "ZEROS"
            | "ZEROES"
            | "HIGH-VALUE"
            | "HIGH-VALUES"
            | "LOW-VALUE"
            | "LOW-VALUES"
            | "QUOTE"
            | "QUOTES"
    )
}

fn is_name_token(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Word | TokenKind::Number)
}

fn next_upper(tokens: &[Token], i: usize) -> Option<&str> {
    tokens.get(i + 1).map(|token| token.text.as_str())
}

fn is_verb(value: &str) -> bool {
    matches!(
        value,
        "ACCEPT"
            | "ADD"
            | "ALTER"
            | "CALL"
            | "CANCEL"
            | "CLOSE"
            | "COMPUTE"
            | "CONTINUE"
            | "DELETE"
            | "DISPLAY"
            | "DIVIDE"
            | "ELSE"
            | "END-ACCEPT"
            | "END-ADD"
            | "END-CALL"
            | "END-COMPUTE"
            | "END-DELETE"
            | "END-DIVIDE"
            | "END-EVALUATE"
            | "END-IF"
            | "END-MOVE"
            | "END-MULTIPLY"
            | "END-PERFORM"
            | "END-READ"
            | "END-RETURN"
            | "END-REWRITE"
            | "END-SEARCH"
            | "END-START"
            | "END-STRING"
            | "END-SUBTRACT"
            | "END-UNSTRING"
            | "END-WRITE"
            | "EVALUATE"
            | "EXIT"
            | "GOBACK"
            | "GO"
            | "IF"
            | "INITIALIZE"
            | "INITIATE"
            | "INSPECT"
            | "MERGE"
            | "MOVE"
            | "MULTIPLY"
            | "OPEN"
            | "PERFORM"
            | "READ"
            | "RELEASE"
            | "RETURN"
            | "REWRITE"
            | "SEARCH"
            | "SET"
            | "SORT"
            | "START"
            | "STOP"
            | "STRING"
            | "SUBTRACT"
            | "UNSTRING"
            | "WHEN"
            | "WRITE"
    )
}

fn has_confusable_numeric_prefix(name: &str) -> bool {
    let prefix = name.split('-').next().unwrap_or(name);
    prefix.chars().next().is_some_and(|c| c.is_ascii_digit())
        && prefix
            .chars()
            .any(|c| matches!(c, 'O' | 'o' | 'I' | 'i' | 'L' | 'l'))
}

fn compute_reachability(nodes: &mut [ProcNode], diagnostics: &mut Vec<Diagnostic>) {
    if nodes.is_empty() {
        return;
    }
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        by_name.entry(node.name.clone()).or_default().push(index);
    }
    let mut duplicate_names: Vec<_> = by_name
        .iter()
        .filter(|(_, indexes)| indexes.len() > 1)
        .collect();
    duplicate_names.sort_by_key(|(_, indexes)| indexes[0]);
    for (name, indexes) in duplicate_names {
        let first = &nodes[indexes[0]];
        let mut diagnostic = Diagnostic::warn(
            "duplicate-procedure-name",
            &first.file,
            first.line,
            Some(name.clone()),
            format!(
                "procedure name {name} occurs {} times; local and qualified references are resolved before ambiguity is reported",
                indexes.len()
            ),
        );
        diagnostic.severity = "info".into();
        diagnostics.push(diagnostic);
    }

    let mut range_ends = vec![None; nodes.len()];
    let mut conditional_gotos = BTreeSet::new();
    let mut applied_goto_end = BTreeMap::new();
    let mut committed_gotos = BTreeSet::new();
    let mut queue = VecDeque::new();
    mark(0, 1, nodes, &mut queue);

    loop {
        while let Some((index, mode)) = queue.pop_front() {
            if mode == 1
                && nodes[index].terminal.is_none()
                && !nodes[index].unconditional_goto
                && index + 1 < nodes.len()
            {
                mark(index + 1, 1, nodes, &mut queue);
            }

            let refs = nodes[index].refs.clone();
            for (ref_index, reference) in refs.into_iter().enumerate() {
                match reference.kind {
                    RefKind::Goto => {
                        let (target, ambiguous) = resolve_node(
                            &by_name,
                            nodes,
                            &reference.target,
                            index,
                            reference.qualifier.as_deref(),
                        );
                        if ambiguous {
                            diagnostics.push(ambiguous_ref(&reference));
                        }
                        if let Some(target) = target {
                            if mode == 2 && same_section_scope(nodes, index, target) {
                                mark(target, 2, nodes, &mut queue);
                            } else if mode == 2 && nodes[index].reach & 1 == 0 {
                                conditional_gotos.insert((index, ref_index, target));
                            } else {
                                mark(target, 1, nodes, &mut queue);
                            }
                        } else {
                            diagnostics.push(unresolved_ref("unresolved-goto", &reference));
                        }
                    }
                    RefKind::Perform => {
                        let (target, ambiguous) = resolve_node(
                            &by_name,
                            nodes,
                            &reference.target,
                            index,
                            reference.qualifier.as_deref(),
                        );
                        if ambiguous {
                            diagnostics.push(ambiguous_ref(&reference));
                        }
                        if let Some(target) = target {
                            if nodes[target].kind == ProcKind::Section {
                                let end = section_end(nodes, target);
                                mark_performed_range(
                                    target,
                                    end,
                                    nodes,
                                    &mut queue,
                                    &mut range_ends,
                                );
                            } else {
                                mark_with_range(
                                    target,
                                    2,
                                    nodes,
                                    &mut queue,
                                    &mut range_ends,
                                    Some(target),
                                );
                            }
                        } else {
                            diagnostics.push(unresolved_ref("unresolved-perform", &reference));
                        }
                    }
                    RefKind::PerformThru => {
                        let (start, start_ambiguous) = resolve_node(
                            &by_name,
                            nodes,
                            &reference.target,
                            index,
                            reference.qualifier.as_deref(),
                        );
                        let end_name = reference.thru_target.clone().unwrap_or_default();
                        let (end, end_ambiguous) =
                            resolve_node(&by_name, nodes, &end_name, index, None);
                        if start_ambiguous || end_ambiguous {
                            diagnostics.push(ambiguous_ref(&reference));
                        }
                        match (start, end) {
                            (Some(start), Some(end)) => {
                                let (lo, hi) = if start <= end {
                                    (start, end)
                                } else {
                                    (end, start)
                                };
                                mark_performed_range(lo, hi, nodes, &mut queue, &mut range_ends);
                            }
                            _ => diagnostics
                                .push(unresolved_ref("unresolved-perform-thru", &reference)),
                        }
                    }
                }
            }
        }

        let mut performed_actions = Vec::new();
        let mut entry_actions = Vec::new();
        for &key in &conditional_gotos {
            if committed_gotos.contains(&key) {
                continue;
            }
            let (source, _, target) = key;
            if nodes[source].reach & 1 != 0 {
                entry_actions.push(key);
                continue;
            }
            if let Some(end) = range_ends[source] {
                if target <= end {
                    if applied_goto_end.get(&key).copied() != Some(end) {
                        performed_actions.push((key, end));
                    }
                    continue;
                }
            }
            entry_actions.push(key);
        }

        if !performed_actions.is_empty() {
            for (key, end) in performed_actions {
                mark_goto_performed_range(key.2, end, nodes, &mut queue, &mut range_ends);
                applied_goto_end.insert(key, end);
            }
            continue;
        }
        if !entry_actions.is_empty() {
            for key in entry_actions {
                committed_gotos.insert(key);
                mark(key.2, 1, nodes, &mut queue);
            }
            continue;
        }
        break;
    }
}

fn mark(index: usize, mode: u8, nodes: &mut [ProcNode], queue: &mut VecDeque<(usize, u8)>) {
    if nodes[index].reach & mode == 0 {
        nodes[index].reach |= mode;
        queue.push_back((index, mode));
    }
}

fn mark_with_range(
    index: usize,
    mode: u8,
    nodes: &mut [ProcNode],
    queue: &mut VecDeque<(usize, u8)>,
    range_ends: &mut [Option<usize>],
    range_end: Option<usize>,
) {
    mark(index, mode, nodes, queue);
    if mode == 2 {
        if let Some(end) = range_end {
            if range_ends[index].is_none_or(|current| end > current) {
                range_ends[index] = Some(end);
            }
        }
    }
}

fn mark_performed_range(
    start: usize,
    end: usize,
    nodes: &mut [ProcNode],
    queue: &mut VecDeque<(usize, u8)>,
    range_ends: &mut [Option<usize>],
) {
    for index in start..=end {
        mark_with_range(index, 2, nodes, queue, range_ends, Some(end));
    }
}

fn mark_goto_performed_range(
    start: usize,
    end: usize,
    nodes: &mut [ProcNode],
    queue: &mut VecDeque<(usize, u8)>,
    range_ends: &mut [Option<usize>],
) {
    for index in start..=end {
        mark_with_range(index, 2, nodes, queue, range_ends, Some(end));
        if nodes[index].terminal.is_some() || nodes[index].unconditional_goto {
            break;
        }
    }
}

fn resolve_node(
    by_name: &HashMap<String, Vec<usize>>,
    nodes: &[ProcNode],
    name: &str,
    source_index: usize,
    qualifier: Option<&str>,
) -> (Option<usize>, bool) {
    let Some(indexes) = by_name.get(name) else {
        return (None, false);
    };

    if let Some(qualifier) = qualifier {
        let qualified: Vec<usize> = indexes
            .iter()
            .copied()
            .filter(|index| scope_name(nodes, *index) == Some(qualifier))
            .collect();
        return (qualified.first().copied(), qualified.len() > 1);
    }

    if indexes.len() == 1 {
        return (indexes.first().copied(), false);
    }

    let source_scope = scope_name(nodes, source_index);
    let local: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| scope_name(nodes, *index) == source_scope)
        .collect();
    let local_len = local.len();
    if let Some(local) = local.first() {
        return (Some(*local), local_len > 1);
    }

    let sections: Vec<usize> = indexes
        .iter()
        .copied()
        .filter(|index| nodes[*index].kind == ProcKind::Section)
        .collect();
    if sections.len() == 1 {
        return (sections.first().copied(), true);
    }

    (indexes.first().copied(), true)
}

fn scope_name(nodes: &[ProcNode], index: usize) -> Option<&str> {
    if nodes[index].kind == ProcKind::Section {
        Some(nodes[index].name.as_str())
    } else {
        nodes[index].section.as_deref()
    }
}

fn same_section_scope(nodes: &[ProcNode], a: usize, b: usize) -> bool {
    scope_name(nodes, a).is_some() && scope_name(nodes, a) == scope_name(nodes, b)
}

fn section_end(nodes: &[ProcNode], section: usize) -> usize {
    let mut end = section;
    for index in (section + 1)..nodes.len() {
        if nodes[index].kind == ProcKind::Section {
            break;
        }
        end = index;
    }
    end
}

fn reference_display(reference: &ProcRef) -> String {
    let mut target = reference.target.clone();
    if let Some(qualifier) = &reference.qualifier {
        target.push_str(" IN ");
        target.push_str(qualifier);
    }
    if let (Some(end), RefKind::PerformThru) = (&reference.thru_target, &reference.kind) {
        target.push_str(" THRU ");
        target.push_str(end);
    }
    target
}

fn ambiguous_ref(reference: &ProcRef) -> Diagnostic {
    let target = reference_display(reference);
    Diagnostic::warn(
        "ambiguous-procedure-reference",
        &reference.file,
        reference.line,
        Some(target.clone()),
        format!(
            "procedure reference {target} is ambiguous after local and qualified resolution; first occurrence used"
        ),
    )
}

fn unresolved_ref(kind: &str, reference: &ProcRef) -> Diagnostic {
    let target = reference_display(reference);
    Diagnostic::warn(
        kind,
        &reference.file,
        reference.line,
        Some(target.clone()),
        format!("procedure reference {target} could not be resolved"),
    )
}
