use crate::emit::{atom, fid, json, json_array};
use crate::model::{ProcKind, ProcRef, Program, RefKind};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

pub fn emit_text_selection(program: &Program, selection: &str) -> Result<String, String> {
    let selection = selection.trim();
    if selection.eq_ignore_ascii_case("full") {
        return Ok(crate::emit::emit_text(program));
    }
    if selection.eq_ignore_ascii_case("summary") {
        return Ok(summary_text(program));
    }
    if matches!(selection, "procedures" | "procs") {
        return Ok(procedures_text(program));
    }
    if matches!(selection, "copies" | "copybooks") {
        return Ok(copies_text(program));
    }
    if matches!(selection, "diagnostics" | "diags") {
        return Ok(diagnostics_text(program));
    }
    if selection == "calls" {
        return Ok(calls_text(program));
    }
    if let Some(name) = selection.strip_prefix("proc:") {
        return Ok(proc_text(program, name));
    }
    if let Some(name) = selection.strip_prefix("callers:") {
        return Ok(callers_text(program, name));
    }
    if let Some(name) = selection.strip_prefix("callees:") {
        return Ok(callees_text(program, name));
    }
    if let Some(symbol) = selection.strip_prefix("flow:") {
        return Ok(flow_text(program, symbol));
    }
    Err(format!(
        "unknown --select value '{selection}'; expected full, summary, procedures, copies, diagnostics, calls, proc:NAME, callers:NAME, callees:NAME, or flow:SYMBOL"
    ))
}

pub fn emit_jsonl_selection(program: &Program, selection: &str) -> Result<String, String> {
    let selection = selection.trim();
    if selection.eq_ignore_ascii_case("full") {
        return Ok(crate::emit::emit_jsonl(program));
    }
    if selection.eq_ignore_ascii_case("summary") {
        return Ok(summary_jsonl(program));
    }
    if matches!(selection, "procedures" | "procs") {
        return Ok(procedures_jsonl(program));
    }
    if matches!(selection, "copies" | "copybooks") {
        return Ok(copies_jsonl(program));
    }
    if matches!(selection, "diagnostics" | "diags") {
        return Ok(diagnostics_jsonl(program));
    }
    if selection == "calls" {
        return Ok(calls_jsonl(program));
    }
    if let Some(name) = selection.strip_prefix("proc:") {
        return Ok(proc_jsonl(program, name));
    }
    if let Some(name) = selection.strip_prefix("callers:") {
        return Ok(callers_jsonl(program, name));
    }
    if let Some(name) = selection.strip_prefix("callees:") {
        return Ok(callees_jsonl(program, name));
    }
    if let Some(symbol) = selection.strip_prefix("flow:") {
        return Ok(flow_jsonl(program, symbol));
    }
    Err(format!(
        "unknown --select value '{selection}'; expected full, summary, procedures, copies, diagnostics, calls, proc:NAME, callers:NAME, callees:NAME, or flow:SYMBOL"
    ))
}

fn summary_text(program: &Program) -> String {
    let files = compact_files(program, CopyMode::Unusual);
    let mut out = String::new();
    write_text_query(&mut out, "summary", None);
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    write_text_copy_summary(&mut out, program);
    for copy in &program.copies {
        if copy.status != "resolved" {
            write_text_copy(&mut out, &files, copy);
        }
    }
    write_text_diag_summary(&mut out, program);
    for node in &program.procedures {
        write_text_proc(&mut out, &files, node);
    }
    for node in &program.procedures {
        for call in &node.calls {
            write_text_call(
                &mut out,
                &files,
                &node.name,
                &call.file,
                &call.target,
                call.line,
            );
        }
    }
    write_text_stats(&mut out, program);
    out
}

fn procedures_text(program: &Program) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut out = String::new();
    write_text_query(&mut out, "procedures", None);
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for node in &program.procedures {
        write_text_proc(&mut out, &files, node);
    }
    write_text_stats(&mut out, program);
    out
}

fn copies_text(program: &Program) -> String {
    let files = compact_files(program, CopyMode::All);
    let mut out = String::new();
    write_text_query(&mut out, "copies", None);
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for copy in &program.copies {
        write_text_copy(&mut out, &files, copy);
    }
    write_text_copy_summary(&mut out, program);
    write_text_stats(&mut out, program);
    out
}

fn diagnostics_text(program: &Program) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut out = String::new();
    write_text_query(&mut out, "diagnostics", None);
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for diagnostic in &program.diagnostics {
        write_text_diag(&mut out, &files, diagnostic);
    }
    write_text_diag_summary(&mut out, program);
    write_text_stats(&mut out, program);
    out
}

fn calls_text(program: &Program) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut out = String::new();
    write_text_query(&mut out, "calls", None);
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for node in &program.procedures {
        for call in &node.calls {
            write_text_call(
                &mut out,
                &files,
                &node.name,
                &call.file,
                &call.target,
                call.line,
            );
        }
    }
    write_text_stats(&mut out, program);
    out
}

fn proc_text(program: &Program, name: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let matches = matching_procedures(program, name);
    let expanded = expanded_sections(program, &matches);
    let edges = edge_facts(program);
    let mut out = String::new();
    write_text_query(&mut out, &format!("proc:{name}"), Some(matches.len()));
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for index in &matches {
        write_text_proc(&mut out, &files, &program.procedures[*index]);
    }
    let mut seen = HashSet::new();
    for edge in &edges {
        let outgoing = expanded.contains(&edge.from_index);
        let incoming = matches.iter().any(|index| edge.affects.contains(index));
        if (outgoing || incoming) && seen.insert(edge.key()) {
            write_text_edge(&mut out, &files, edge);
        }
    }
    for index in &expanded {
        let node = &program.procedures[*index];
        for call in &node.calls {
            write_text_call(
                &mut out,
                &files,
                &node.name,
                &call.file,
                &call.target,
                call.line,
            );
        }
        for flow in &node.flows {
            write_text_flow(&mut out, &files, &node.name, flow);
        }
    }
    for diagnostic in &program.diagnostics {
        if diagnostic
            .target
            .as_deref()
            .is_some_and(|target| target.eq_ignore_ascii_case(name))
        {
            write_text_diag(&mut out, &files, diagnostic);
        }
    }
    write_text_stats(&mut out, program);
    out
}

fn callers_text(program: &Program, name: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let matches = matching_procedures(program, name);
    let edges = edge_facts(program);
    let mut out = String::new();
    write_text_query(&mut out, &format!("callers:{name}"), Some(matches.len()));
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for index in &matches {
        write_text_proc(&mut out, &files, &program.procedures[*index]);
    }
    for edge in &edges {
        if matches.iter().any(|index| edge.affects.contains(index)) {
            write_text_edge(&mut out, &files, edge);
        }
    }
    write_text_stats(&mut out, program);
    out
}

fn callees_text(program: &Program, name: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let matches = matching_procedures(program, name);
    let expanded = expanded_sections(program, &matches);
    let edges = edge_facts(program);
    let mut out = String::new();
    write_text_query(&mut out, &format!("callees:{name}"), Some(matches.len()));
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for index in &matches {
        write_text_proc(&mut out, &files, &program.procedures[*index]);
    }
    for edge in &edges {
        if expanded.contains(&edge.from_index) {
            write_text_edge(&mut out, &files, edge);
        }
    }
    write_text_stats(&mut out, program);
    out
}

fn flow_text(program: &Program, symbol: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut count = 0usize;
    let mut out = String::new();
    write_text_query(&mut out, &format!("flow:{symbol}"), None);
    write_text_meta(&mut out, program);
    write_text_files(&mut out, &files);
    for node in &program.procedures {
        for flow in &node.flows {
            if flow_matches(flow, symbol) {
                count += 1;
                write_text_flow(&mut out, &files, &node.name, flow);
            }
        }
    }
    let _ = writeln!(out, "query-stats matches={count}");
    write_text_stats(&mut out, program);
    out
}

fn summary_jsonl(program: &Program) -> String {
    let files = compact_files(program, CopyMode::Unusual);
    let mut out = String::new();
    write_json_query(&mut out, "summary", None);
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    write_json_copy_summary(&mut out, program);
    for copy in &program.copies {
        if copy.status != "resolved" {
            write_json_copy(&mut out, &files, copy);
        }
    }
    write_json_diag_summary(&mut out, program);
    for node in &program.procedures {
        write_json_proc(&mut out, &files, node);
    }
    for node in &program.procedures {
        for call in &node.calls {
            write_json_call(
                &mut out,
                &files,
                &node.name,
                &call.file,
                &call.target,
                call.line,
            );
        }
    }
    write_json_stats(&mut out, program);
    out
}

fn procedures_jsonl(program: &Program) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut out = String::new();
    write_json_query(&mut out, "procedures", None);
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for node in &program.procedures {
        write_json_proc(&mut out, &files, node);
    }
    write_json_stats(&mut out, program);
    out
}

fn copies_jsonl(program: &Program) -> String {
    let files = compact_files(program, CopyMode::All);
    let mut out = String::new();
    write_json_query(&mut out, "copies", None);
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for copy in &program.copies {
        write_json_copy(&mut out, &files, copy);
    }
    write_json_copy_summary(&mut out, program);
    write_json_stats(&mut out, program);
    out
}

fn diagnostics_jsonl(program: &Program) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut out = String::new();
    write_json_query(&mut out, "diagnostics", None);
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for diagnostic in &program.diagnostics {
        write_json_diag(&mut out, &files, diagnostic);
    }
    write_json_diag_summary(&mut out, program);
    write_json_stats(&mut out, program);
    out
}

fn calls_jsonl(program: &Program) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut out = String::new();
    write_json_query(&mut out, "calls", None);
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for node in &program.procedures {
        for call in &node.calls {
            write_json_call(
                &mut out,
                &files,
                &node.name,
                &call.file,
                &call.target,
                call.line,
            );
        }
    }
    write_json_stats(&mut out, program);
    out
}

fn proc_jsonl(program: &Program, name: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let matches = matching_procedures(program, name);
    let expanded = expanded_sections(program, &matches);
    let edges = edge_facts(program);
    let mut out = String::new();
    write_json_query(&mut out, &format!("proc:{name}"), Some(matches.len()));
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for index in &matches {
        write_json_proc(&mut out, &files, &program.procedures[*index]);
    }
    let mut seen = HashSet::new();
    for edge in &edges {
        let outgoing = expanded.contains(&edge.from_index);
        let incoming = matches.iter().any(|index| edge.affects.contains(index));
        if (outgoing || incoming) && seen.insert(edge.key()) {
            write_json_edge(&mut out, &files, edge);
        }
    }
    for index in &expanded {
        let node = &program.procedures[*index];
        for call in &node.calls {
            write_json_call(
                &mut out,
                &files,
                &node.name,
                &call.file,
                &call.target,
                call.line,
            );
        }
        for flow in &node.flows {
            write_json_flow(&mut out, &files, &node.name, flow);
        }
    }
    for diagnostic in &program.diagnostics {
        if diagnostic
            .target
            .as_deref()
            .is_some_and(|target| target.eq_ignore_ascii_case(name))
        {
            write_json_diag(&mut out, &files, diagnostic);
        }
    }
    write_json_stats(&mut out, program);
    out
}

fn callers_jsonl(program: &Program, name: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let matches = matching_procedures(program, name);
    let edges = edge_facts(program);
    let mut out = String::new();
    write_json_query(&mut out, &format!("callers:{name}"), Some(matches.len()));
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for index in &matches {
        write_json_proc(&mut out, &files, &program.procedures[*index]);
    }
    for edge in &edges {
        if matches.iter().any(|index| edge.affects.contains(index)) {
            write_json_edge(&mut out, &files, edge);
        }
    }
    write_json_stats(&mut out, program);
    out
}

fn callees_jsonl(program: &Program, name: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let matches = matching_procedures(program, name);
    let expanded = expanded_sections(program, &matches);
    let edges = edge_facts(program);
    let mut out = String::new();
    write_json_query(&mut out, &format!("callees:{name}"), Some(matches.len()));
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for index in &matches {
        write_json_proc(&mut out, &files, &program.procedures[*index]);
    }
    for edge in &edges {
        if expanded.contains(&edge.from_index) {
            write_json_edge(&mut out, &files, edge);
        }
    }
    write_json_stats(&mut out, program);
    out
}

fn flow_jsonl(program: &Program, symbol: &str) -> String {
    let files = compact_files(program, CopyMode::None);
    let mut count = 0usize;
    let mut out = String::new();
    write_json_query(&mut out, &format!("flow:{symbol}"), None);
    write_json_meta(&mut out, program);
    write_json_files(&mut out, &files);
    for node in &program.procedures {
        for flow in &node.flows {
            if flow_matches(flow, symbol) {
                count += 1;
                write_json_flow(&mut out, &files, &node.name, flow);
            }
        }
    }
    let _ = writeln!(out, "{{\"type\":\"query-stats\",\"matches\":{count}}}");
    write_json_stats(&mut out, program);
    out
}

#[derive(Clone, Copy)]
enum CopyMode {
    None,
    Unusual,
    All,
}

fn compact_files(program: &Program, copy_mode: CopyMode) -> Vec<String> {
    let mut files = Vec::new();
    add_compact_file(&mut files, &program.path.to_string_lossy());
    for copy in &program.copies {
        let include = match copy_mode {
            CopyMode::None => false,
            CopyMode::Unusual => copy.status != "resolved",
            CopyMode::All => true,
        };
        if include {
            add_compact_file(&mut files, &copy.origin_file);
            if let Some(path) = &copy.resolved_path {
                add_compact_file(&mut files, path);
            }
        }
    }
    for node in &program.procedures {
        add_compact_file(&mut files, &node.file);
        for reference in &node.refs {
            add_compact_file(&mut files, &reference.file);
        }
        for call in &node.calls {
            add_compact_file(&mut files, &call.file);
        }
        for flow in &node.flows {
            add_compact_file(&mut files, &flow.file);
        }
    }
    for diagnostic in &program.diagnostics {
        add_compact_file(&mut files, &diagnostic.file);
    }
    files
}

fn add_compact_file(files: &mut Vec<String>, file: &str) {
    if !file.is_empty() && !files.iter().any(|existing| existing == file) {
        files.push(file.to_string());
    }
}

struct EdgeFact<'a> {
    file: &'a str,
    kind: &'static str,
    from: &'a str,
    to: String,
    qualifier: Option<&'a str>,
    line: usize,
    resolution: &'static str,
    from_index: usize,
    affects: Vec<usize>,
}

impl EdgeFact<'_> {
    fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}",
            self.kind, self.from, self.to, self.line, self.resolution
        )
    }
}

fn edge_facts<'a>(program: &'a Program) -> Vec<EdgeFact<'a>> {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, node) in program.procedures.iter().enumerate() {
        by_name.entry(node.name.as_str()).or_default().push(index);
    }

    let mut edges = Vec::new();
    for (index, node) in program.procedures.iter().enumerate() {
        if node.terminal.is_none()
            && !node.unconditional_goto
            && index + 1 < program.procedures.len()
        {
            let next = &program.procedures[index + 1];
            edges.push(EdgeFact {
                file: next.file.as_str(),
                kind: "fallthrough",
                from: node.name.as_str(),
                to: next.name.clone(),
                qualifier: None,
                line: next.line,
                resolution: "resolved",
                from_index: index,
                affects: vec![index + 1],
            });
        }
        for reference in &node.refs {
            let to = match reference.kind {
                RefKind::PerformThru => format!(
                    "{}..{}",
                    reference.target,
                    reference.thru_target.as_deref().unwrap_or("?")
                ),
                _ => reference.target.clone(),
            };
            let (resolution, affects) = reference_resolution(program, &by_name, reference, index);
            edges.push(EdgeFact {
                file: reference.file.as_str(),
                kind: reference.kind.as_str(),
                from: node.name.as_str(),
                to,
                qualifier: reference.qualifier.as_deref(),
                line: reference.line,
                resolution,
                from_index: index,
                affects,
            });
        }
    }
    edges
}

fn reference_resolution(
    program: &Program,
    by_name: &HashMap<&str, Vec<usize>>,
    reference: &ProcRef,
    source_index: usize,
) -> (&'static str, Vec<usize>) {
    match reference.kind {
        RefKind::Goto => {
            if let Some(target) = resolve_one(
                program,
                by_name,
                &reference.target,
                source_index,
                reference.qualifier.as_deref(),
            ) {
                ("resolved", vec![target])
            } else {
                ("unresolved", Vec::new())
            }
        }
        RefKind::Perform => {
            if let Some(target) = resolve_one(
                program,
                by_name,
                &reference.target,
                source_index,
                reference.qualifier.as_deref(),
            ) {
                if program.procedures[target].kind == ProcKind::Section {
                    let end = section_end(program, target);
                    ("resolved", (target..=end).collect())
                } else {
                    ("resolved", vec![target])
                }
            } else {
                ("unresolved", Vec::new())
            }
        }
        RefKind::PerformThru => {
            let start = resolve_one(
                program,
                by_name,
                &reference.target,
                source_index,
                reference.qualifier.as_deref(),
            );
            let end = reference
                .thru_target
                .as_deref()
                .and_then(|name| resolve_one(program, by_name, name, source_index, None));
            match (start, end) {
                (Some(start), Some(end)) => {
                    let (lo, hi) = if start <= end {
                        (start, end)
                    } else {
                        (end, start)
                    };
                    ("resolved", (lo..=hi).collect())
                }
                _ => ("unresolved", Vec::new()),
            }
        }
    }
}

fn resolve_one(
    program: &Program,
    by_name: &HashMap<&str, Vec<usize>>,
    name: &str,
    source_index: usize,
    qualifier: Option<&str>,
) -> Option<usize> {
    let indexes = by_name.get(name)?;
    if let Some(qualifier) = qualifier {
        return indexes
            .iter()
            .copied()
            .find(|index| scope_name(program, *index) == Some(qualifier));
    }
    if indexes.len() == 1 {
        return indexes.first().copied();
    }
    let source_scope = scope_name(program, source_index);
    if let Some(index) = indexes
        .iter()
        .copied()
        .find(|index| scope_name(program, *index) == source_scope)
    {
        return Some(index);
    }
    if let Some(index) = indexes
        .iter()
        .copied()
        .find(|index| program.procedures[*index].kind == ProcKind::Section)
    {
        return Some(index);
    }
    indexes.first().copied()
}

fn scope_name(program: &Program, index: usize) -> Option<&str> {
    let node = &program.procedures[index];
    if node.kind == ProcKind::Section {
        Some(node.name.as_str())
    } else {
        node.section.as_deref()
    }
}

fn section_end(program: &Program, section: usize) -> usize {
    let mut end = section;
    for index in (section + 1)..program.procedures.len() {
        if program.procedures[index].kind == ProcKind::Section {
            break;
        }
        end = index;
    }
    end
}

fn matching_procedures(program: &Program, name: &str) -> Vec<usize> {
    program
        .procedures
        .iter()
        .enumerate()
        .filter_map(|(index, node)| node.name.eq_ignore_ascii_case(name).then_some(index))
        .collect()
}

fn expanded_sections(program: &Program, matches: &[usize]) -> HashSet<usize> {
    let mut out = HashSet::new();
    for index in matches {
        out.insert(*index);
        if program.procedures[*index].kind == ProcKind::Section {
            for member in *index..=section_end(program, *index) {
                out.insert(member);
            }
        }
    }
    out
}

fn flow_matches(flow: &crate::model::Flow, symbol: &str) -> bool {
    flow.reads
        .iter()
        .chain(flow.writes.iter())
        .any(|operand| operand_matches(operand, symbol))
}

fn operand_matches(operand: &str, symbol: &str) -> bool {
    operand.eq_ignore_ascii_case(symbol)
        || operand
            .split_once(':')
            .is_some_and(|(_, value)| value.eq_ignore_ascii_case(symbol))
}

fn copy_counts(program: &Program) -> (usize, usize, usize, usize, usize) {
    let mut resolved = 0usize;
    let mut template = 0usize;
    let mut unresolved = 0usize;
    let mut cycle = 0usize;
    let mut other = 0usize;
    for copy in &program.copies {
        match copy.status.as_str() {
            "resolved" => resolved += 1,
            "resolved-template" => template += 1,
            "unresolved" => unresolved += 1,
            "cycle" => cycle += 1,
            _ => other += 1,
        }
    }
    (resolved, template, unresolved, cycle, other)
}

fn diagnostic_counts(program: &Program) -> BTreeMap<&str, usize> {
    let mut counts = BTreeMap::new();
    for diagnostic in &program.diagnostics {
        *counts.entry(diagnostic.kind.as_str()).or_insert(0) += 1;
    }
    counts
}

fn write_text_query(out: &mut String, select: &str, matches: Option<usize>) {
    if let Some(matches) = matches {
        let _ = writeln!(out, "query select={} matches={}", atom(select), matches);
    } else {
        let _ = writeln!(out, "query select={}", atom(select));
    }
}

fn write_text_meta(out: &mut String, program: &Program) {
    let copy_resolved = program
        .copies
        .iter()
        .filter(|copy| copy.status.starts_with("resolved"))
        .count();
    let _ = writeln!(
        out,
        "meta format=legible/1 program={} path={} source_format={} lines={} expanded_lines={} bytes={} copybooks={} reachability=conservative-static",
        atom(&program.program_id),
        atom(&program.path.to_string_lossy()),
        program.source_format.as_str(),
        program.physical_lines,
        program.expanded_lines,
        program.bytes,
        copy_resolved
    );
}

fn write_text_files(out: &mut String, files: &[String]) {
    for (index, file) in files.iter().enumerate() {
        let _ = writeln!(out, "file id={} path={}", index + 1, atom(file));
    }
}

fn write_text_copy(out: &mut String, files: &[String], copy: &crate::model::CopyEvent) {
    let path_file = copy
        .resolved_path
        .as_deref()
        .map(|path| fid(files, path))
        .unwrap_or(0);
    let _ = writeln!(
        out,
        "copy file={} line={} name={} status={} path_file={} depth={}",
        fid(files, &copy.origin_file),
        copy.line,
        atom(&copy.name),
        copy.status,
        path_file,
        copy.depth
    );
}

fn write_text_copy_summary(out: &mut String, program: &Program) {
    let (resolved, template, unresolved, cycle, other) = copy_counts(program);
    let _ = writeln!(
        out,
        "copy-summary total={} resolved={} resolved-template={} unresolved={} cycle={} other={}",
        program.copies.len(),
        resolved,
        template,
        unresolved,
        cycle,
        other
    );
}

fn write_text_diag_summary(out: &mut String, program: &Program) {
    for (kind, count) in diagnostic_counts(program) {
        let _ = writeln!(out, "diag-summary kind={} count={}", atom(kind), count);
    }
}

fn write_text_proc(out: &mut String, files: &[String], node: &crate::model::ProcNode) {
    let _ = writeln!(
        out,
        "proc file={} name={} kind={} line={} section={} reach={} terminal={} unconditional_goto={}",
        fid(files, &node.file),
        atom(&node.name),
        node.kind.as_str(),
        node.line,
        node.section.as_deref().map(atom).unwrap_or_else(|| "-".into()),
        node.reach_label(),
        node.terminal.as_deref().unwrap_or("-"),
        node.unconditional_goto
    );
}

fn write_text_edge(out: &mut String, files: &[String], edge: &EdgeFact<'_>) {
    let _ = writeln!(
        out,
        "edge file={} kind={} from={} to={} qualifier={} line={} resolution={}",
        fid(files, edge.file),
        edge.kind,
        atom(edge.from),
        atom(&edge.to),
        edge.qualifier.map(atom).unwrap_or_else(|| "-".into()),
        edge.line,
        edge.resolution
    );
}

fn write_text_call(
    out: &mut String,
    files: &[String],
    from: &str,
    file: &str,
    target: &str,
    line: usize,
) {
    let _ = writeln!(
        out,
        "call file={} from={} target={} line={}",
        fid(files, file),
        atom(from),
        atom(target),
        line
    );
}

fn write_text_flow(out: &mut String, files: &[String], from: &str, flow: &crate::model::Flow) {
    let _ = writeln!(
        out,
        "flow file={} from={} op={} line={} read={} write={}",
        fid(files, &flow.file),
        atom(from),
        flow.op,
        flow.line,
        list(&flow.reads),
        list(&flow.writes)
    );
}

fn write_text_diag(out: &mut String, files: &[String], diagnostic: &crate::model::Diagnostic) {
    let _ = writeln!(
        out,
        "diag file={} severity={} kind={} line={} target={} message={}",
        fid(files, &diagnostic.file),
        diagnostic.severity,
        atom(&diagnostic.kind),
        diagnostic.line,
        diagnostic
            .target
            .as_deref()
            .map(atom)
            .unwrap_or_else(|| "-".into()),
        atom(&diagnostic.message)
    );
}

fn write_text_stats(out: &mut String, program: &Program) {
    let reachable = program
        .procedures
        .iter()
        .filter(|node| node.reach != 0)
        .count();
    let refs = program
        .procedures
        .iter()
        .map(|node| node.refs.len())
        .sum::<usize>();
    let calls = program
        .procedures
        .iter()
        .map(|node| node.calls.len())
        .sum::<usize>();
    let flows = program
        .procedures
        .iter()
        .map(|node| node.flows.len())
        .sum::<usize>();
    let _ = writeln!(
        out,
        "stats procedures={} reachable={} unreachable={} procedure_refs={} external_calls={} data_items={} flows={} copies={} diagnostics={}",
        program.procedures.len(),
        reachable,
        program.procedures.len().saturating_sub(reachable),
        refs,
        calls,
        program.data_items.len(),
        flows,
        program.copies.len(),
        program.diagnostics.len()
    );
}

fn write_json_query(out: &mut String, select: &str, matches: Option<usize>) {
    if let Some(matches) = matches {
        let _ = writeln!(
            out,
            "{{\"type\":\"query\",\"select\":{},\"matches\":{}}}",
            json(select),
            matches
        );
    } else {
        let _ = writeln!(out, "{{\"type\":\"query\",\"select\":{}}}", json(select));
    }
}

fn write_json_meta(out: &mut String, program: &Program) {
    let copy_resolved = program
        .copies
        .iter()
        .filter(|copy| copy.status.starts_with("resolved"))
        .count();
    let _ = writeln!(
        out,
        "{{\"type\":\"meta\",\"format\":\"legible/1\",\"program\":{},\"path\":{},\"source_format\":\"{}\",\"lines\":{},\"expanded_lines\":{},\"bytes\":{},\"copybooks\":{},\"reachability\":\"conservative-static\"}}",
        json(&program.program_id),
        json(&program.path.to_string_lossy()),
        program.source_format.as_str(),
        program.physical_lines,
        program.expanded_lines,
        program.bytes,
        copy_resolved
    );
}

fn write_json_files(out: &mut String, files: &[String]) {
    for (index, file) in files.iter().enumerate() {
        let _ = writeln!(
            out,
            "{{\"type\":\"file\",\"id\":{},\"path\":{}}}",
            index + 1,
            json(file)
        );
    }
}

fn write_json_copy(out: &mut String, files: &[String], copy: &crate::model::CopyEvent) {
    let path_file = copy
        .resolved_path
        .as_deref()
        .map(|path| fid(files, path))
        .unwrap_or(0);
    let _ = writeln!(
        out,
        "{{\"type\":\"copy\",\"file\":{},\"line\":{},\"name\":{},\"status\":{},\"path_file\":{},\"depth\":{}}}",
        fid(files, &copy.origin_file),
        copy.line,
        json(&copy.name),
        json(&copy.status),
        path_file,
        copy.depth
    );
}

fn write_json_copy_summary(out: &mut String, program: &Program) {
    let (resolved, template, unresolved, cycle, other) = copy_counts(program);
    let _ = writeln!(
        out,
        "{{\"type\":\"copy-summary\",\"total\":{},\"resolved\":{},\"resolved_template\":{},\"unresolved\":{},\"cycle\":{},\"other\":{}}}",
        program.copies.len(),
        resolved,
        template,
        unresolved,
        cycle,
        other
    );
}

fn write_json_diag_summary(out: &mut String, program: &Program) {
    for (kind, count) in diagnostic_counts(program) {
        let _ = writeln!(
            out,
            "{{\"type\":\"diag-summary\",\"kind\":{},\"count\":{}}}",
            json(kind),
            count
        );
    }
}

fn write_json_proc(out: &mut String, files: &[String], node: &crate::model::ProcNode) {
    let _ = writeln!(
        out,
        "{{\"type\":\"proc\",\"file\":{},\"name\":{},\"kind\":\"{}\",\"line\":{},\"section\":{},\"reach\":\"{}\",\"terminal\":{},\"unconditional_goto\":{}}}",
        fid(files, &node.file),
        json(&node.name),
        node.kind.as_str(),
        node.line,
        node.section.as_deref().map(json).unwrap_or_else(|| "null".into()),
        node.reach_label(),
        node.terminal.as_deref().map(json).unwrap_or_else(|| "null".into()),
        node.unconditional_goto
    );
}

fn write_json_edge(out: &mut String, files: &[String], edge: &EdgeFact<'_>) {
    let _ = writeln!(
        out,
        "{{\"type\":\"edge\",\"file\":{},\"kind\":\"{}\",\"from\":{},\"to\":{},\"qualifier\":{},\"line\":{},\"resolution\":\"{}\"}}",
        fid(files, edge.file),
        edge.kind,
        json(edge.from),
        json(&edge.to),
        edge.qualifier.map(json).unwrap_or_else(|| "null".into()),
        edge.line,
        edge.resolution
    );
}

fn write_json_call(
    out: &mut String,
    files: &[String],
    from: &str,
    file: &str,
    target: &str,
    line: usize,
) {
    let _ = writeln!(
        out,
        "{{\"type\":\"call\",\"file\":{},\"from\":{},\"target\":{},\"line\":{}}}",
        fid(files, file),
        json(from),
        json(target),
        line
    );
}

fn write_json_flow(out: &mut String, files: &[String], from: &str, flow: &crate::model::Flow) {
    let _ = writeln!(
        out,
        "{{\"type\":\"flow\",\"file\":{},\"from\":{},\"op\":{},\"line\":{},\"reads\":{},\"writes\":{}}}",
        fid(files, &flow.file),
        json(from),
        json(&flow.op),
        flow.line,
        json_array(&flow.reads),
        json_array(&flow.writes)
    );
}

fn write_json_diag(out: &mut String, files: &[String], diagnostic: &crate::model::Diagnostic) {
    let _ = writeln!(
        out,
        "{{\"type\":\"diagnostic\",\"file\":{},\"severity\":{},\"kind\":{},\"line\":{},\"target\":{},\"message\":{}}}",
        fid(files, &diagnostic.file),
        json(&diagnostic.severity),
        json(&diagnostic.kind),
        diagnostic.line,
        diagnostic.target.as_deref().map(json).unwrap_or_else(|| "null".into()),
        json(&diagnostic.message)
    );
}

fn write_json_stats(out: &mut String, program: &Program) {
    let reachable = program
        .procedures
        .iter()
        .filter(|node| node.reach != 0)
        .count();
    let refs = program
        .procedures
        .iter()
        .map(|node| node.refs.len())
        .sum::<usize>();
    let calls = program
        .procedures
        .iter()
        .map(|node| node.calls.len())
        .sum::<usize>();
    let flows = program
        .procedures
        .iter()
        .map(|node| node.flows.len())
        .sum::<usize>();
    let _ = writeln!(
        out,
        "{{\"type\":\"stats\",\"procedures\":{},\"reachable\":{},\"unreachable\":{},\"procedure_refs\":{},\"external_calls\":{},\"data_items\":{},\"flows\":{},\"copies\":{},\"diagnostics\":{}}}",
        program.procedures.len(),
        reachable,
        program.procedures.len().saturating_sub(reachable),
        refs,
        calls,
        program.data_items.len(),
        flows,
        program.copies.len(),
        program.diagnostics.len()
    );
}

fn list(values: &[String]) -> String {
    if values.is_empty() {
        "-".into()
    } else {
        values
            .iter()
            .map(|value| atom(value))
            .collect::<Vec<_>>()
            .join(",")
    }
}
