use crate::model::{ProcKind, Program, RefKind};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

fn push_atom(out: &mut String, value: &str) {
    if is_atom_text(value) {
        out.push_str(value);
    } else {
        push_json_escaped(out, value);
    }
}

fn push_atom_opt(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => push_atom(out, value),
        None => out.push('-'),
    }
}

fn push_atom_list(out: &mut String, values: &[String]) {
    if values.is_empty() {
        out.push('-');
        return;
    }
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        push_atom(out, value);
    }
}

pub fn emit_text(program: &Program) -> String {
    let files = file_table(program);
    let file_ids = FileIds::new(&files);
    let mut out = String::with_capacity(estimated_capacity(program, false));
    let copy_resolved = program
        .copies
        .iter()
        .filter(|copy| copy.status.starts_with("resolved"))
        .count();
    out.push_str("meta format=legible/1 program=");
    push_atom(&mut out, &program.program_id);
    out.push_str(" path=");
    push_atom(&mut out, &program.path.to_string_lossy());
    out.push_str(" source_format=");
    out.push_str(program.source_format.as_str());
    out.push_str(" lines=");
    push_usize(&mut out, program.physical_lines);
    out.push_str(" expanded_lines=");
    push_usize(&mut out, program.expanded_lines);
    out.push_str(" bytes=");
    push_usize(&mut out, program.bytes);
    out.push_str(" copybooks=");
    push_usize(&mut out, copy_resolved);
    out.push_str(" reachability=conservative-static\n");
    for (index, file) in file_ids.as_slice().iter().enumerate() {
        out.push_str("file id=");
        push_usize(&mut out, index + 1);
        out.push_str(" path=");
        push_atom(&mut out, file);
        out.push('\n');
    }

    for copy in &program.copies {
        let path_file = copy
            .resolved_path
            .as_deref()
            .map(|path| file_ids.fid(path))
            .unwrap_or(0);
        out.push_str("copy file=");
        push_usize(&mut out, file_ids.fid(&copy.origin_file));
        out.push_str(" line=");
        push_usize(&mut out, copy.line);
        out.push_str(" name=");
        push_atom(&mut out, &copy.name);
        out.push_str(" status=");
        out.push_str(&copy.status);
        out.push_str(" path_file=");
        push_usize(&mut out, path_file);
        out.push_str(" depth=");
        push_usize(&mut out, copy.depth);
        out.push('\n');
    }

    for item in &program.data_items {
        out.push_str("data file=");
        push_usize(&mut out, file_ids.fid(&item.file));
        out.push_str(" name=");
        push_atom(&mut out, &item.name);
        out.push_str(" level=");
        push_usize(&mut out, usize::from(item.level));
        out.push_str(" line=");
        push_usize(&mut out, item.line);
        out.push_str(" parent=");
        push_atom_opt(&mut out, item.parent.as_deref());
        out.push_str(" pic=");
        push_atom_opt(&mut out, item.pic.as_deref());
        out.push('\n');
    }

    for node in &program.procedures {
        out.push_str("proc file=");
        push_usize(&mut out, file_ids.fid(&node.file));
        out.push_str(" name=");
        push_atom(&mut out, &node.name);
        out.push_str(" kind=");
        out.push_str(node.kind.as_str());
        out.push_str(" line=");
        push_usize(&mut out, node.line);
        out.push_str(" section=");
        push_atom_opt(&mut out, node.section.as_deref());
        out.push_str(" reach=");
        out.push_str(node.reach_label());
        out.push_str(" terminal=");
        out.push_str(node.terminal.as_deref().unwrap_or("-"));
        out.push_str(" unconditional_goto=");
        out.push_str(if node.unconditional_goto {
            "true"
        } else {
            "false"
        });
        out.push('\n');
    }

    let by_name = procedure_name_map(program);
    for (index, node) in program.procedures.iter().enumerate() {
        if node.terminal.is_none()
            && !node.unconditional_goto
            && index + 1 < program.procedures.len()
        {
            let next = &program.procedures[index + 1];
            out.push_str("edge file=");
            push_usize(&mut out, file_ids.fid(&next.file));
            out.push_str(" kind=fallthrough from=");
            push_atom(&mut out, &node.name);
            out.push_str(" to=");
            push_atom(&mut out, &next.name);
            out.push_str(" line=");
            push_usize(&mut out, next.line);
            out.push_str(" resolution=resolved\n");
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
            out.push_str("edge file=");
            push_usize(&mut out, file_ids.fid(&reference.file));
            out.push_str(" kind=");
            out.push_str(reference.kind.as_str());
            out.push_str(" from=");
            push_atom(&mut out, &node.name);
            out.push_str(" to=");
            push_atom(&mut out, &to);
            out.push_str(" qualifier=");
            push_atom_opt(&mut out, reference.qualifier.as_deref());
            out.push_str(" line=");
            push_usize(&mut out, reference.line);
            out.push_str(" resolution=");
            out.push_str(resolution);
            out.push('\n');
        }
        for call in &node.calls {
            out.push_str("call file=");
            push_usize(&mut out, file_ids.fid(&call.file));
            out.push_str(" from=");
            push_atom(&mut out, &node.name);
            out.push_str(" target=");
            push_atom(&mut out, &call.target);
            out.push_str(" line=");
            push_usize(&mut out, call.line);
            out.push('\n');
        }
        for flow in &node.flows {
            out.push_str("flow file=");
            push_usize(&mut out, file_ids.fid(&flow.file));
            out.push_str(" from=");
            push_atom(&mut out, &node.name);
            out.push_str(" op=");
            out.push_str(&flow.op);
            out.push_str(" line=");
            push_usize(&mut out, flow.line);
            out.push_str(" read=");
            push_atom_list(&mut out, &flow.reads);
            out.push_str(" write=");
            push_atom_list(&mut out, &flow.writes);
            out.push('\n');
        }
    }

    for diagnostic in &program.diagnostics {
        out.push_str("diag file=");
        push_usize(&mut out, file_ids.fid(&diagnostic.file));
        out.push_str(" severity=");
        out.push_str(&diagnostic.severity);
        out.push_str(" kind=");
        push_atom(&mut out, &diagnostic.kind);
        out.push_str(" line=");
        push_usize(&mut out, diagnostic.line);
        out.push_str(" target=");
        push_atom_opt(&mut out, diagnostic.target.as_deref());
        out.push_str(" message=");
        push_atom(&mut out, &diagnostic.message);
        out.push('\n');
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
    out.push_str("stats procedures=");
    push_usize(&mut out, program.procedures.len());
    out.push_str(" reachable=");
    push_usize(&mut out, reachable);
    out.push_str(" unreachable=");
    push_usize(&mut out, program.procedures.len().saturating_sub(reachable));
    out.push_str(" procedure_refs=");
    push_usize(&mut out, refs);
    out.push_str(" external_calls=");
    push_usize(&mut out, calls);
    out.push_str(" data_items=");
    push_usize(&mut out, program.data_items.len());
    out.push_str(" flows=");
    push_usize(&mut out, flows);
    out.push_str(" copies=");
    push_usize(&mut out, program.copies.len());
    out.push_str(" diagnostics=");
    push_usize(&mut out, program.diagnostics.len());
    out.push('\n');
    out
}

fn push_usize(out: &mut String, mut value: usize) {
    if value == 0 {
        out.push('0');
        return;
    }
    let mut digits = [0u8; 20];
    let mut pos = digits.len();
    while value != 0 {
        pos -= 1;
        digits[pos] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    out.push_str(std::str::from_utf8(&digits[pos..]).unwrap());
}

fn push_json_escaped(out: &mut String, input: &str) {
    out.push('"');
    let mut start = 0usize;
    for (index, byte) in input.as_bytes().iter().enumerate() {
        let escape = match *byte {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x00..=0x1f => None,
            _ => continue,
        };
        if start < index {
            out.push_str(&input[start..index]);
        }
        if let Some(escape) = escape {
            out.push_str(escape);
        } else {
            let _ = write!(out, "\\u{:04x}", byte);
        }
        start = index + 1;
    }
    if start < input.len() {
        out.push_str(&input[start..]);
    }
    out.push('"');
}

fn push_json_opt(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => push_json_escaped(out, value),
        None => out.push_str("null"),
    }
}

fn push_json_array(out: &mut String, values: &[String]) {
    out.push('[');
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        push_json_escaped(out, value);
    }
    out.push(']');
}

pub fn emit_jsonl(program: &Program) -> String {
    let files = file_table(program);
    let file_ids = FileIds::new(&files);
    let mut out = String::with_capacity(estimated_capacity(program, true));
    let copy_resolved = program
        .copies
        .iter()
        .filter(|copy| copy.status.starts_with("resolved"))
        .count();
    out.push_str("{\"type\":\"meta\",\"format\":\"legible/1\",\"program\":");
    push_json_escaped(&mut out, &program.program_id);
    out.push_str(",\"path\":");
    push_json_escaped(&mut out, &program.path.to_string_lossy());
    out.push_str(",\"source_format\":\"");
    out.push_str(program.source_format.as_str());
    out.push_str("\",\"lines\":");
    push_usize(&mut out, program.physical_lines);
    out.push_str(",\"expanded_lines\":");
    push_usize(&mut out, program.expanded_lines);
    out.push_str(",\"bytes\":");
    push_usize(&mut out, program.bytes);
    out.push_str(",\"copybooks\":");
    push_usize(&mut out, copy_resolved);
    out.push_str(",\"reachability\":\"conservative-static\"}\n");
    for (index, file) in file_ids.as_slice().iter().enumerate() {
        out.push_str("{\"type\":\"file\",\"id\":");
        push_usize(&mut out, index + 1);
        out.push_str(",\"path\":");
        push_json_escaped(&mut out, file);
        out.push_str("}\n");
    }
    for copy in &program.copies {
        let path_file = copy
            .resolved_path
            .as_deref()
            .map(|path| file_ids.fid(path))
            .unwrap_or(0);
        out.push_str("{\"type\":\"copy\",\"file\":");
        push_usize(&mut out, file_ids.fid(&copy.origin_file));
        out.push_str(",\"line\":");
        push_usize(&mut out, copy.line);
        out.push_str(",\"name\":");
        push_json_escaped(&mut out, &copy.name);
        out.push_str(",\"status\":");
        push_json_escaped(&mut out, &copy.status);
        out.push_str(",\"path_file\":");
        push_usize(&mut out, path_file);
        out.push_str(",\"depth\":");
        push_usize(&mut out, copy.depth);
        out.push_str("}\n");
    }
    for item in &program.data_items {
        out.push_str("{\"type\":\"data\",\"file\":");
        push_usize(&mut out, file_ids.fid(&item.file));
        out.push_str(",\"name\":");
        push_json_escaped(&mut out, &item.name);
        out.push_str(",\"level\":");
        push_usize(&mut out, usize::from(item.level));
        out.push_str(",\"line\":");
        push_usize(&mut out, item.line);
        out.push_str(",\"parent\":");
        push_json_opt(&mut out, item.parent.as_deref());
        out.push_str(",\"pic\":");
        push_json_opt(&mut out, item.pic.as_deref());
        out.push_str("}\n");
    }
    for node in &program.procedures {
        out.push_str("{\"type\":\"proc\",\"file\":");
        push_usize(&mut out, file_ids.fid(&node.file));
        out.push_str(",\"name\":");
        push_json_escaped(&mut out, &node.name);
        out.push_str(",\"kind\":\"");
        out.push_str(node.kind.as_str());
        out.push_str("\",\"line\":");
        push_usize(&mut out, node.line);
        out.push_str(",\"section\":");
        push_json_opt(&mut out, node.section.as_deref());
        out.push_str(",\"reach\":\"");
        out.push_str(node.reach_label());
        out.push_str("\",\"terminal\":");
        push_json_opt(&mut out, node.terminal.as_deref());
        out.push_str(",\"unconditional_goto\":");
        out.push_str(if node.unconditional_goto {
            "true"
        } else {
            "false"
        });
        out.push_str("}\n");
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
                file_ids.fid(&next.file),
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
                file_ids.fid(&reference.file),
                reference.kind.as_str(),
                &node.name,
                &to,
                reference.line,
                resolution,
                reference.qualifier.as_deref(),
            );
        }
        for call in &node.calls {
            out.push_str("{\"type\":\"call\",\"file\":");
            push_usize(&mut out, file_ids.fid(&call.file));
            out.push_str(",\"from\":");
            push_json_escaped(&mut out, &node.name);
            out.push_str(",\"target\":");
            push_json_escaped(&mut out, &call.target);
            out.push_str(",\"line\":");
            push_usize(&mut out, call.line);
            out.push_str("}\n");
        }
        for flow in &node.flows {
            out.push_str("{\"type\":\"flow\",\"file\":");
            push_usize(&mut out, file_ids.fid(&flow.file));
            out.push_str(",\"from\":");
            push_json_escaped(&mut out, &node.name);
            out.push_str(",\"op\":");
            push_json_escaped(&mut out, &flow.op);
            out.push_str(",\"line\":");
            push_usize(&mut out, flow.line);
            out.push_str(",\"reads\":");
            push_json_array(&mut out, &flow.reads);
            out.push_str(",\"writes\":");
            push_json_array(&mut out, &flow.writes);
            out.push_str("}\n");
        }
    }
    for diagnostic in &program.diagnostics {
        out.push_str("{\"type\":\"diagnostic\",\"file\":");
        push_usize(&mut out, file_ids.fid(&diagnostic.file));
        out.push_str(",\"severity\":");
        push_json_escaped(&mut out, &diagnostic.severity);
        out.push_str(",\"kind\":");
        push_json_escaped(&mut out, &diagnostic.kind);
        out.push_str(",\"line\":");
        push_usize(&mut out, diagnostic.line);
        out.push_str(",\"target\":");
        push_json_opt(&mut out, diagnostic.target.as_deref());
        out.push_str(",\"message\":");
        push_json_escaped(&mut out, &diagnostic.message);
        out.push_str("}\n");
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
    out.push_str("{\"type\":\"stats\",\"procedures\":");
    push_usize(&mut out, program.procedures.len());
    out.push_str(",\"reachable\":");
    push_usize(&mut out, reachable);
    out.push_str(",\"unreachable\":");
    push_usize(&mut out, program.procedures.len().saturating_sub(reachable));
    out.push_str(",\"procedure_refs\":");
    push_usize(&mut out, refs);
    out.push_str(",\"external_calls\":");
    push_usize(&mut out, calls);
    out.push_str(",\"data_items\":");
    push_usize(&mut out, program.data_items.len());
    out.push_str(",\"flows\":");
    push_usize(&mut out, flows);
    out.push_str(",\"copies\":");
    push_usize(&mut out, program.copies.len());
    out.push_str(",\"diagnostics\":");
    push_usize(&mut out, program.diagnostics.len());
    out.push_str("}\n");
    out
}

fn estimated_capacity(program: &Program, json: bool) -> usize {
    let references = program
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
    let records = program.copies.len()
        + program.data_items.len()
        + program.procedures.len()
        + references
        + calls
        + flows
        + program.diagnostics.len()
        + 8;
    records * if json { 160 } else { 128 }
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
    out.push_str("{\"type\":\"edge\",\"file\":");
    push_usize(out, file);
    out.push_str(",\"kind\":\"");
    out.push_str(kind);
    out.push_str("\",\"from\":");
    push_json_escaped(out, from);
    out.push_str(",\"to\":");
    push_json_escaped(out, to);
    out.push_str(",\"qualifier\":");
    push_json_opt(out, qualifier);
    out.push_str(",\"line\":");
    push_usize(out, line);
    out.push_str(",\"resolution\":\"");
    out.push_str(resolution);
    out.push_str("\"}\n");
}

pub(crate) fn file_table(program: &Program) -> Vec<String> {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    add_file(&mut files, &mut seen, &program.path.to_string_lossy());
    for copy in &program.copies {
        add_file(&mut files, &mut seen, &copy.origin_file);
        if let Some(path) = &copy.resolved_path {
            add_file(&mut files, &mut seen, path);
        }
    }
    for item in &program.data_items {
        add_file(&mut files, &mut seen, &item.file);
    }
    for node in &program.procedures {
        add_file(&mut files, &mut seen, &node.file);
        for reference in &node.refs {
            add_file(&mut files, &mut seen, &reference.file);
        }
        for call in &node.calls {
            add_file(&mut files, &mut seen, &call.file);
        }
        for flow in &node.flows {
            add_file(&mut files, &mut seen, &flow.file);
        }
    }
    for diagnostic in &program.diagnostics {
        add_file(&mut files, &mut seen, &diagnostic.file);
    }
    files
}

fn add_file(files: &mut Vec<String>, seen: &mut HashSet<String>, file: &str) {
    if file.is_empty() || seen.contains(file) {
        return;
    }
    seen.insert(file.to_string());
    files.push(file.to_string());
}

pub(crate) struct FileIds<'a> {
    files: &'a [String],
    ids: HashMap<&'a str, usize>,
}

impl<'a> FileIds<'a> {
    pub(crate) fn new(files: &'a [String]) -> Self {
        let ids = files
            .iter()
            .enumerate()
            .map(|(index, file)| (file.as_str(), index + 1))
            .collect();
        Self { files, ids }
    }

    pub(crate) fn fid(&self, file: &str) -> usize {
        self.ids.get(file).copied().unwrap_or(0)
    }

    pub(crate) fn as_slice(&self) -> &'a [String] {
        self.files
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

fn is_atom_text(input: &str) -> bool {
    !input.is_empty()
        && input
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '@'))
}

pub(crate) fn atom(input: &str) -> String {
    if is_atom_text(input) {
        input.to_string()
    } else {
        json(input)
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
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    let mut start = 0usize;
    for (index, byte) in input.as_bytes().iter().enumerate() {
        let escape = match *byte {
            b'"' => Some("\\\""),
            b'\\' => Some("\\\\"),
            b'\n' => Some("\\n"),
            b'\r' => Some("\\r"),
            b'\t' => Some("\\t"),
            0x00..=0x1f => None,
            _ => continue,
        };
        if start < index {
            out.push_str(&input[start..index]);
        }
        if let Some(escape) = escape {
            out.push_str(escape);
        } else {
            let _ = write!(out, "\\u{:04x}", byte);
        }
        start = index + 1;
    }
    if start < input.len() {
        out.push_str(&input[start..]);
    }
    out.push('"');
    out
}
