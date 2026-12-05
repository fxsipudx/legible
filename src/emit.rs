use crate::model::{ProcKind, Program, RefKind};
use std::collections::HashMap;
use std::fmt::Write as _;

pub fn emit_text(program: &Program) -> String {
    let files = file_table(program);
    let mut out = String::new();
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
    for (index, file) in files.iter().enumerate() {
        let _ = writeln!(out, "file id={} path={}", index + 1, atom(file));
    }

    for copy in &program.copies {
        let path_file = copy
            .resolved_path
            .as_deref()
            .map(|path| fid(&files, path))
            .unwrap_or(0);
        let _ = writeln!(
            out,
            "copy file={} line={} name={} status={} path_file={} depth={}",
            fid(&files, &copy.origin_file),
            copy.line,
            atom(&copy.name),
            copy.status,
            path_file,
            copy.depth
        );
    }

    for item in &program.data_items {
        let _ = writeln!(
            out,
            "data file={} name={} level={} line={} parent={} pic={}",
            fid(&files, &item.file),
            atom(&item.name),
            item.level,
            item.line,
            item.parent
                .as_deref()
                .map(atom)
                .unwrap_or_else(|| "-".into()),
            item.pic.as_deref().map(atom).unwrap_or_else(|| "-".into())
        );
    }

    for node in &program.procedures {
        let _ = writeln!(
            out,
            "proc file={} name={} kind={} line={} section={} reach={} terminal={} unconditional_goto={}",
            fid(&files, &node.file),
            atom(&node.name),
            node.kind.as_str(),
            node.line,
            node.section.as_deref().map(atom).unwrap_or_else(|| "-".into()),
            node.reach_label(),
            node.terminal.as_deref().unwrap_or("-"),
            node.unconditional_goto
        );
    }

    let by_name = procedure_name_map(program);
    for (index, node) in program.procedures.iter().enumerate() {
        if node.terminal.is_none()
            && !node.unconditional_goto
            && index + 1 < program.procedures.len()
        {
            let next = &program.procedures[index + 1];
            let _ = writeln!(
                out,
                "edge file={} kind=fallthrough from={} to={} line={} resolution=resolved",
                fid(&files, &next.file),
                atom(&node.name),
                atom(&next.name),
                next.line
            );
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
            let resolution = if reference.kind == RefKind::PerformThru {
                let start = resolve_name(
                    &by_name,
                    program,
                    &reference.target,
                    index,
                    reference.qualifier.as_deref(),
                );
                let end = reference
                    .thru_target
                    .as_deref()
                    .and_then(|name| resolve_name(&by_name, program, name, index, None));
                if start.is_some() && end.is_some() {
                    "resolved"
                } else {
                    "unresolved"
                }
            } else if resolve_name(
                &by_name,
                program,
                &reference.target,
                index,
                reference.qualifier.as_deref(),
            )
            .is_some()
            {
                "resolved"
            } else {
                "unresolved"
            };
            let _ = writeln!(
                out,
                "edge file={} kind={} from={} to={} qualifier={} line={} resolution={}",
                fid(&files, &reference.file),
                reference.kind.as_str(),
                atom(&node.name),
                atom(&to),
                reference
                    .qualifier
                    .as_deref()
                    .map(atom)
                    .unwrap_or_else(|| "-".into()),
                reference.line,
                resolution
            );
        }
        for call in &node.calls {
            let _ = writeln!(
                out,
                "call file={} from={} target={} line={}",
                fid(&files, &call.file),
                atom(&node.name),
                atom(&call.target),
                call.line
            );
        }
        for flow in &node.flows {
            let _ = writeln!(
                out,
                "flow file={} from={} op={} line={} read={} write={}",
                fid(&files, &flow.file),
                atom(&node.name),
                flow.op,
                flow.line,
                list(&flow.reads),
                list(&flow.writes)
            );
        }
    }

    for diagnostic in &program.diagnostics {
        let _ = writeln!(
            out,
            "diag file={} severity={} kind={} line={} target={} message={}",
            fid(&files, &diagnostic.file),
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
    out
}

pub fn emit_jsonl(program: &Program) -> String {
    let files = file_table(program);
    let mut out = String::new();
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
    for (index, file) in files.iter().enumerate() {
        let _ = writeln!(
            out,
            "{{\"type\":\"file\",\"id\":{},\"path\":{}}}",
            index + 1,
            json(file)
        );
    }
    for copy in &program.copies {
        let path_file = copy
            .resolved_path
            .as_deref()
            .map(|path| fid(&files, path))
            .unwrap_or(0);
        let _ = writeln!(
            out,
            "{{\"type\":\"copy\",\"file\":{},\"line\":{},\"name\":{},\"status\":{},\"path_file\":{},\"depth\":{}}}",
            fid(&files, &copy.origin_file),
            copy.line,
            json(&copy.name),
            json(&copy.status),
            path_file,
            copy.depth
        );
    }
    for item in &program.data_items {
        let _ = writeln!(
            out,
            "{{\"type\":\"data\",\"file\":{},\"name\":{},\"level\":{},\"line\":{},\"parent\":{},\"pic\":{}}}",
            fid(&files, &item.file),
            json(&item.name),
            item.level,
            item.line,
            item.parent.as_deref().map(json).unwrap_or_else(|| "null".into()),
            item.pic.as_deref().map(json).unwrap_or_else(|| "null".into())
        );
    }
    for node in &program.procedures {
        let _ = writeln!(
            out,
            "{{\"type\":\"proc\",\"file\":{},\"name\":{},\"kind\":\"{}\",\"line\":{},\"section\":{},\"reach\":\"{}\",\"terminal\":{},\"unconditional_goto\":{}}}",
            fid(&files, &node.file),
            json(&node.name),
            node.kind.as_str(),
            node.line,
            node.section.as_deref().map(json).unwrap_or_else(|| "null".into()),
            node.reach_label(),
            node.terminal.as_deref().map(json).unwrap_or_else(|| "null".into()),
            node.unconditional_goto
        );
    }
    let by_name = procedure_name_map(program);
    for (index, node) in program.procedures.iter().enumerate() {
        if node.terminal.is_none()
            && !node.unconditional_goto
            && index + 1 < program.procedures.len()
        {
            let next = &program.procedures[index + 1];
            write_json_edge(
                &mut out,
                fid(&files, &next.file),
                "fallthrough",
                &node.name,
                &next.name,
                next.line,
                "resolved",
                None,
            );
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
            let resolution = if reference.kind == RefKind::PerformThru {
                let start = resolve_name(
                    &by_name,
                    program,
                    &reference.target,
                    index,
                    reference.qualifier.as_deref(),
                );
                let end = reference
                    .thru_target
                    .as_deref()
                    .and_then(|name| resolve_name(&by_name, program, name, index, None));
                if start.is_some() && end.is_some() {
                    "resolved"
                } else {
                    "unresolved"
                }
            } else if resolve_name(
                &by_name,
                program,
                &reference.target,
                index,
                reference.qualifier.as_deref(),
            )
            .is_some()
            {
                "resolved"
            } else {
                "unresolved"
            };
            write_json_edge(
                &mut out,
                fid(&files, &reference.file),
                reference.kind.as_str(),
                &node.name,
                &to,
                reference.line,
                resolution,
                reference.qualifier.as_deref(),
            );
        }
        for call in &node.calls {
            let _ = writeln!(
                out,
                "{{\"type\":\"call\",\"file\":{},\"from\":{},\"target\":{},\"line\":{}}}",
                fid(&files, &call.file),
                json(&node.name),
                json(&call.target),
                call.line
            );
        }
        for flow in &node.flows {
            let _ = writeln!(
                out,
                "{{\"type\":\"flow\",\"file\":{},\"from\":{},\"op\":{},\"line\":{},\"reads\":{},\"writes\":{}}}",
                fid(&files, &flow.file),
                json(&node.name),
                json(&flow.op),
                flow.line,
                json_array(&flow.reads),
                json_array(&flow.writes)
            );
        }
    }
    for diagnostic in &program.diagnostics {
        let _ = writeln!(
            out,
            "{{\"type\":\"diagnostic\",\"file\":{},\"severity\":{},\"kind\":{},\"line\":{},\"target\":{},\"message\":{}}}",
            fid(&files, &diagnostic.file),
            json(&diagnostic.severity),
            json(&diagnostic.kind),
            diagnostic.line,
            diagnostic.target.as_deref().map(json).unwrap_or_else(|| "null".into()),
            json(&diagnostic.message)
        );
    }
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
    out
}

fn write_json_edge(
    out: &mut String,
    file: usize,
    kind: &str,
    from: &str,
    to: &str,
    line: usize,
    resolution: &str,
    qualifier: Option<&str>,
) {
    let _ = writeln!(
        out,
        "{{\"type\":\"edge\",\"file\":{},\"kind\":\"{}\",\"from\":{},\"to\":{},\"qualifier\":{},\"line\":{},\"resolution\":\"{}\"}}",
        file,
        kind,
        json(from),
        json(to),
        qualifier.map(json).unwrap_or_else(|| "null".into()),
        line,
        resolution
    );
}

pub(crate) fn file_table(program: &Program) -> Vec<String> {
    let mut files = Vec::new();
    add_file(&mut files, &program.path.to_string_lossy());
    for copy in &program.copies {
        add_file(&mut files, &copy.origin_file);
        if let Some(path) = &copy.resolved_path {
            add_file(&mut files, path);
        }
    }
    for item in &program.data_items {
        add_file(&mut files, &item.file);
    }
    for node in &program.procedures {
        add_file(&mut files, &node.file);
        for reference in &node.refs {
            add_file(&mut files, &reference.file);
        }
        for call in &node.calls {
            add_file(&mut files, &call.file);
        }
        for flow in &node.flows {
            add_file(&mut files, &flow.file);
        }
    }
    for diagnostic in &program.diagnostics {
        add_file(&mut files, &diagnostic.file);
    }
    files
}

fn add_file(files: &mut Vec<String>, file: &str) {
    if !file.is_empty() && !files.iter().any(|existing| existing == file) {
        files.push(file.to_string());
    }
}

pub(crate) fn fid(files: &[String], file: &str) -> usize {
    files
        .iter()
        .position(|candidate| candidate == file)
        .map(|index| index + 1)
        .unwrap_or(0)
}

fn procedure_name_map(program: &Program) -> HashMap<&str, Vec<usize>> {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, node) in program.procedures.iter().enumerate() {
        by_name.entry(node.name.as_str()).or_default().push(index);
    }
    by_name
}

fn resolve_name<'a>(
    by_name: &HashMap<&str, Vec<usize>>,
    program: &'a Program,
    name: &str,
    source_index: usize,
    qualifier: Option<&str>,
) -> Option<&'a crate::model::ProcNode> {
    fn scope<'a>(program: &'a Program, index: usize) -> Option<&'a str> {
        let node = &program.procedures[index];
        if node.kind == ProcKind::Section {
            Some(node.name.as_str())
        } else {
            node.section.as_deref()
        }
    }

    let indexes = by_name.get(name)?;
    if let Some(qualifier) = qualifier {
        return indexes
            .iter()
            .find(|index| scope(program, **index) == Some(qualifier))
            .map(|index| &program.procedures[*index]);
    }
    if indexes.len() == 1 {
        return indexes.first().map(|index| &program.procedures[*index]);
    }
    let source_scope = scope(program, source_index);
    if let Some(index) = indexes
        .iter()
        .find(|index| scope(program, **index) == source_scope)
    {
        return Some(&program.procedures[*index]);
    }
    if let Some(index) = indexes
        .iter()
        .find(|index| program.procedures[**index].kind == ProcKind::Section)
    {
        return Some(&program.procedures[*index]);
    }
    indexes.first().map(|index| &program.procedures[*index])
}

pub(crate) fn atom(input: &str) -> String {
    if !input.is_empty()
        && input
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '@'))
    {
        input.to_string()
    } else {
        json(input)
    }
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

pub(crate) fn json_array(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| json(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(crate) fn json(input: &str) -> String {
    let mut out = String::from("\"");
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}
