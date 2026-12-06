use crate::emit::atom;
use crate::model::{ProcKind, ProcNode, Program, RefKind};
use crate::{parse, source};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::fs;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

pub struct IndexOptions<'a> {
    pub root: &'a Path,
    pub out_dir: &'a Path,
    pub copy_paths: &'a [PathBuf],
    pub source_format: &'a str,
    pub encoding: &'a str,
    pub jobs: usize,
}

struct AnalyzedProgram {
    rel_path: String,
    program: Program,
}

struct AnalysisResult {
    rel_path: String,
    program: Option<Program>,
}

#[derive(Default)]
struct IndexCounts {
    programs: usize,
    calls: usize,
    copies: usize,
    procedures: usize,
    edges: usize,
    flows: usize,
    diagnostics: usize,
    errors: usize,
}

pub fn run_index(options: &IndexOptions<'_>) -> Result<(usize, usize, u128), String> {
    let started = Instant::now();
    let mut files = Vec::new();
    collect_cobol_files(options.root, &mut files)?;
    files.sort();
    if files.is_empty() {
        return Err(format!(
            "no COBOL files found under {}",
            options.root.display()
        ));
    }
    fs::create_dir_all(options.out_dir)
        .map_err(|err| format!("{}: {err}", options.out_dir.display()))?;

    let workers = options.jobs.min(files.len()).max(1);
    let copy_cache = source::CopyCache::new();
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<AnalysisResult>();
    let mut results = Vec::new();

    thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let files = &files;
            let next = &next;
            let copy_cache = &copy_cache;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= files.len() {
                    break;
                }
                let result = analyze_one(&files[index], options, copy_cache);
                let _ = tx.send(result);
            });
        }
        drop(tx);
        while let Ok(result) = rx.recv() {
            results.push(result);
        }
    });

    let mut normalizer = PathNormalizer::new(options.root);
    let mut analyzed = Vec::new();
    let mut errors = 0usize;
    for mut result in results {
        if let Some(mut program) = result.program.take() {
            normalize_program_paths(&mut program, &mut normalizer);
            analyzed.push(AnalyzedProgram {
                rel_path: result.rel_path,
                program,
            });
        } else {
            errors += 1;
        }
    }
    analyzed.sort_by(|a, b| {
        a.program
            .program_id
            .cmp(&b.program.program_id)
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });

    let counts = write_index_files(&analyzed, options.out_dir, errors)?;
    let wall_us = started.elapsed().as_micros();
    println!(
        "index-stats programs={} calls={} copies={} procedures={} edges={} flows={} diagnostics={} errors={} wall_us={}",
        counts.programs,
        counts.calls,
        counts.copies,
        counts.procedures,
        counts.edges,
        counts.flows,
        counts.diagnostics,
        counts.errors,
        wall_us
    );
    Ok((counts.programs, counts.errors, wall_us))
}

fn analyze_one(
    path: &Path,
    options: &IndexOptions<'_>,
    copy_cache: &source::CopyCache,
) -> AnalysisResult {
    let rel_path = relative_slash_path(path, options.root);
    let expanded = match source::expand_source_with_encoding(
        path,
        options.copy_paths,
        options.source_format,
        options.encoding,
        copy_cache,
        false,
    ) {
        Ok(expanded) => expanded,
        Err(_err) => {
            return AnalysisResult {
                rel_path,
                program: None,
            }
        }
    };
    let mut program = parse::analyze(expanded, path.to_path_buf());
    program.data_items = Vec::new();
    AnalysisResult {
        rel_path,
        program: Some(program),
    }
}

fn collect_cobol_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_cobol_files(&path, out)?;
        } else if is_cobol_program(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn is_cobol_program(path: &Path) -> bool {
    path.extension()
        .map(|extension| {
            let extension = extension.to_string_lossy().to_ascii_lowercase();
            matches!(extension.as_str(), "cbl" | "cob" | "cobol" | "cob85")
        })
        .unwrap_or(false)
}

fn relative_slash_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

struct PathNormalizer {
    raw_root: PathBuf,
    root: PathBuf,
    cache: HashMap<String, String>,
}

impl PathNormalizer {
    fn new(root: &Path) -> Self {
        let abs = absolute_path(root);
        let canon = fs::canonicalize(&abs).unwrap_or_else(|_| abs.clone());
        Self {
            raw_root: root.to_path_buf(),
            root: canon,
            cache: HashMap::new(),
        }
    }

    fn normalize(&mut self, value: &str) -> String {
        if let Some(cached) = self.cache.get(value) {
            return cached.clone();
        }
        let path = Path::new(value);
        let normalized = if let Ok(relative) = path.strip_prefix(&self.raw_root) {
            relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        } else {
            let absolute = absolute_path(path);
            let comparable = fs::canonicalize(&absolute).unwrap_or(absolute);
            if let Ok(relative) = comparable.strip_prefix(&self.root) {
                relative
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            } else {
                value.replace('\\', "/")
            }
        };
        self.cache.insert(value.to_string(), normalized.clone());
        normalized
    }
}

fn absolute_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn normalize_program_paths(program: &mut Program, normalizer: &mut PathNormalizer) {
    program.path = PathBuf::from(normalizer.normalize(&program.path.to_string_lossy()));
    for copy in &mut program.copies {
        copy.origin_file = normalizer.normalize(&copy.origin_file);
        if let Some(path) = &copy.resolved_path {
            copy.resolved_path = Some(normalizer.normalize(path));
        }
    }
    for node in &mut program.procedures {
        node.file = normalizer.normalize(&node.file);
        for reference in &mut node.refs {
            reference.file = normalizer.normalize(&reference.file);
        }
        for call in &mut node.calls {
            call.file = normalizer.normalize(&call.file);
        }
        for flow in &mut node.flows {
            flow.file = normalizer.normalize(&flow.file);
        }
    }
    for diagnostic in &mut program.diagnostics {
        diagnostic.file = normalizer.normalize(&diagnostic.file);
    }
}

fn open_buffered(out_dir: &Path, name: &str) -> Result<BufWriter<fs::File>, String> {
    let path = out_dir.join(name);
    let file = fs::File::create(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(BufWriter::with_capacity(256 * 1024, file))
}

fn flush_buf(
    writer: &mut BufWriter<fs::File>,
    buf: &mut String,
    out_dir: &Path,
    name: &str,
) -> Result<(), String> {
    if !buf.is_empty() {
        writer
            .write_all(buf.as_bytes())
            .map_err(|err| format!("{}: {err}", out_dir.join(name).display()))?;
        buf.clear();
    }
    Ok(())
}

fn write_index_files(
    programs: &[AnalyzedProgram],
    out_dir: &Path,
    errors: usize,
) -> Result<IndexCounts, String> {
    let mut counts = IndexCounts {
        errors,
        ..IndexCounts::default()
    };
    let mut programs_w = open_buffered(out_dir, "programs.jsonl")?;
    let mut calls_w = open_buffered(out_dir, "calls.jsonl")?;
    let mut copies_w = open_buffered(out_dir, "copies.jsonl")?;
    let mut procedures_w = open_buffered(out_dir, "procedures.jsonl")?;
    let mut edges_w = open_buffered(out_dir, "edges.jsonl")?;
    let mut flows_w = open_buffered(out_dir, "flows.jsonl")?;
    let mut diagnostics_w = open_buffered(out_dir, "diagnostics.jsonl")?;

    let mut programs_out = String::with_capacity(16 * 1024);
    let mut calls_out = String::with_capacity(32 * 1024);
    let mut copies_out = String::with_capacity(32 * 1024);
    let mut procedures_out = String::with_capacity(64 * 1024);
    let mut edges_out = String::with_capacity(128 * 1024);
    let mut flows_out = String::with_capacity(256 * 1024);
    let mut diagnostics_out = String::with_capacity(16 * 1024);

    for item in programs {
        write_program_index_rows(
            item,
            &mut programs_out,
            &mut calls_out,
            &mut copies_out,
            &mut procedures_out,
            &mut edges_out,
            &mut flows_out,
            &mut diagnostics_out,
            &mut counts,
        );
        flush_buf(
            &mut programs_w,
            &mut programs_out,
            out_dir,
            "programs.jsonl",
        )?;
        flush_buf(&mut calls_w, &mut calls_out, out_dir, "calls.jsonl")?;
        flush_buf(&mut copies_w, &mut copies_out, out_dir, "copies.jsonl")?;
        flush_buf(
            &mut procedures_w,
            &mut procedures_out,
            out_dir,
            "procedures.jsonl",
        )?;
        flush_buf(&mut edges_w, &mut edges_out, out_dir, "edges.jsonl")?;
        flush_buf(&mut flows_w, &mut flows_out, out_dir, "flows.jsonl")?;
        flush_buf(
            &mut diagnostics_w,
            &mut diagnostics_out,
            out_dir,
            "diagnostics.jsonl",
        )?;
    }

    for (name, mut writer) in [
        ("programs.jsonl", programs_w),
        ("calls.jsonl", calls_w),
        ("copies.jsonl", copies_w),
        ("procedures.jsonl", procedures_w),
        ("edges.jsonl", edges_w),
        ("flows.jsonl", flows_w),
        ("diagnostics.jsonl", diagnostics_w),
    ] {
        writer
            .flush()
            .map_err(|err| format!("{}: {err}", out_dir.join(name).display()))?;
    }
    write_file(out_dir, "INDEX_GUIDE.md", INDEX_GUIDE)?;
    Ok(counts)
}

fn write_file(out_dir: &Path, name: &str, contents: &str) -> Result<(), String> {
    let path = out_dir.join(name);
    fs::write(&path, contents).map_err(|err| format!("{}: {err}", path.display()))
}

#[allow(clippy::too_many_arguments)]
fn write_program_index_rows(
    item: &AnalyzedProgram,
    programs_out: &mut String,
    calls_out: &mut String,
    copies_out: &mut String,
    procedures_out: &mut String,
    edges_out: &mut String,
    flows_out: &mut String,
    diagnostics_out: &mut String,
    counts: &mut IndexCounts,
) {
    let program = &item.program;
    let program_name = &program.program_id;
    let total_calls = program
        .procedures
        .iter()
        .map(|node| node.calls.len())
        .sum::<usize>();
    let dynamic_calls = program
        .procedures
        .iter()
        .flat_map(|node| &node.calls)
        .filter(|call| call.target.starts_with("variable:"))
        .count();
    let unreachable = program
        .procedures
        .iter()
        .filter(|node| node.reach_label() == "none")
        .count();
    let unresolved_copies = program
        .copies
        .iter()
        .filter(|copy| copy.status == "unresolved")
        .count();

    programs_out.push_str("{\"program\":");
    push_json_str(programs_out, program_name);
    programs_out.push_str(",\"path\":");
    push_json_str(programs_out, &item.rel_path);
    programs_out.push_str(",\"lines\":");
    push_usize(programs_out, program.physical_lines);
    programs_out.push_str(",\"bytes\":");
    push_usize(programs_out, program.bytes);
    programs_out.push_str(",\"procedures\":");
    push_usize(programs_out, program.procedures.len());
    programs_out.push_str(",\"unreachable_procedures\":");
    push_usize(programs_out, unreachable);
    programs_out.push_str(",\"static_calls\":");
    push_usize(programs_out, total_calls - dynamic_calls);
    programs_out.push_str(",\"dynamic_calls\":");
    push_usize(programs_out, dynamic_calls);
    programs_out.push_str(",\"copy_events\":");
    push_usize(programs_out, program.copies.len());
    programs_out.push_str(",\"unresolved_copies\":");
    push_usize(programs_out, unresolved_copies);
    programs_out.push_str("}\n");
    counts.programs += 1;

    let mut name_counts: HashMap<&str, usize> = HashMap::new();
    for node in &program.procedures {
        *name_counts.entry(node.name.as_str()).or_insert(0) += 1;
    }
    for node in &program.procedures {
        for call in &node.calls {
            let dynamic = call.target.starts_with("variable:");
            calls_out.push_str("{\"program\":");
            push_json_str(calls_out, program_name);
            calls_out.push_str(",\"file\":");
            push_json_str(calls_out, &call.file);
            calls_out.push_str(",\"from\":");
            push_json_str(calls_out, &node.name);
            calls_out.push_str(",\"target\":");
            push_json_str(calls_out, &call.target);
            calls_out.push_str(",\"line\":");
            push_usize(calls_out, call.line);
            calls_out.push_str(",\"dynamic\":");
            calls_out.push_str(if dynamic { "true" } else { "false" });
            calls_out.push_str(",\"from_reach\":");
            if name_counts.get(node.name.as_str()).copied() == Some(1) {
                push_json_str(calls_out, node.reach_label());
            } else {
                calls_out.push_str("null");
            }
            calls_out.push_str("}\n");
            counts.calls += 1;
        }
    }

    for copy in &program.copies {
        copies_out.push_str("{\"program\":");
        push_json_str(copies_out, program_name);
        copies_out.push_str(",\"file\":");
        push_json_str(copies_out, &copy.origin_file);
        copies_out.push_str(",\"line\":");
        push_usize(copies_out, copy.line);
        copies_out.push_str(",\"name\":");
        push_json_str(copies_out, &copy.name);
        copies_out.push_str(",\"status\":");
        push_json_str(copies_out, &copy.status);
        copies_out.push_str(",\"path_file\":");
        match &copy.resolved_path {
            Some(path) => push_json_str(copies_out, path),
            None => copies_out.push_str("null"),
        }
        copies_out.push_str(",\"depth\":");
        push_usize(copies_out, copy.depth);
        copies_out.push_str("}\n");
        counts.copies += 1;
    }

    for node in &program.procedures {
        procedures_out.push_str("{\"program\":");
        push_json_str(procedures_out, program_name);
        procedures_out.push_str(",\"file\":");
        push_json_str(procedures_out, &node.file);
        procedures_out.push_str(",\"name\":");
        push_json_str(procedures_out, &node.name);
        procedures_out.push_str(",\"kind\":\"");
        procedures_out.push_str(node.kind.as_str());
        procedures_out.push_str("\",\"line\":");
        push_usize(procedures_out, node.line);
        procedures_out.push_str(",\"section\":");
        push_json_opt(procedures_out, node.section.as_deref());
        procedures_out.push_str(",\"reach\":\"");
        procedures_out.push_str(node.reach_label());
        procedures_out.push_str("\",\"terminal\":");
        push_json_opt(procedures_out, node.terminal.as_deref());
        procedures_out.push_str(",\"unconditional_goto\":");
        procedures_out.push_str(if node.unconditional_goto {
            "true"
        } else {
            "false"
        });
        procedures_out.push_str("}\n");
        counts.procedures += 1;
    }

    let by_name = procedure_name_map(program);
    for (index, node) in program.procedures.iter().enumerate() {
        if node.terminal.is_none()
            && !node.unconditional_goto
            && index + 1 < program.procedures.len()
        {
            let next = &program.procedures[index + 1];
            write_index_edge(
                edges_out,
                program_name,
                &next.file,
                "fallthrough",
                &node.name,
                &next.name,
                None,
                next.line,
                "resolved",
            );
            counts.edges += 1;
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
            write_index_edge(
                edges_out,
                program_name,
                &reference.file,
                reference.kind.as_str(),
                &node.name,
                &to,
                reference.qualifier.as_deref(),
                reference.line,
                resolution,
            );
            counts.edges += 1;
        }
    }

    for node in &program.procedures {
        for flow in &node.flows {
            flows_out.push_str("{\"program\":");
            push_json_str(flows_out, program_name);
            flows_out.push_str(",\"file\":");
            push_json_str(flows_out, &flow.file);
            flows_out.push_str(",\"from\":");
            push_json_str(flows_out, &node.name);
            flows_out.push_str(",\"op\":");
            push_json_str(flows_out, &flow.op);
            flows_out.push_str(",\"line\":");
            push_usize(flows_out, flow.line);
            flows_out.push_str(",\"reads\":");
            push_json_array(flows_out, &flow.reads);
            flows_out.push_str(",\"writes\":");
            push_json_array(flows_out, &flow.writes);
            flows_out.push_str("}\n");
            counts.flows += 1;
        }
    }

    for diagnostic in &program.diagnostics {
        diagnostics_out.push_str("{\"program\":");
        push_json_str(diagnostics_out, program_name);
        diagnostics_out.push_str(",\"file\":");
        push_json_str(diagnostics_out, &diagnostic.file);
        diagnostics_out.push_str(",\"severity\":");
        push_json_str(diagnostics_out, &diagnostic.severity);
        diagnostics_out.push_str(",\"kind\":");
        push_json_str(diagnostics_out, &diagnostic.kind);
        diagnostics_out.push_str(",\"line\":");
        push_usize(diagnostics_out, diagnostic.line);
        diagnostics_out.push_str(",\"target\":");
        push_json_opt(diagnostics_out, diagnostic.target.as_deref());
        diagnostics_out.push_str(",\"message\":");
        push_json_str(diagnostics_out, &diagnostic.message);
        diagnostics_out.push_str("}\n");
        counts.diagnostics += 1;
    }
}

#[allow(clippy::too_many_arguments)]
fn write_index_edge(
    out: &mut String,
    program: &str,
    file: &str,
    kind: &str,
    from: &str,
    to: &str,
    qualifier: Option<&str>,
    line: usize,
    resolution: &str,
) {
    out.push_str("{\"program\":");
    push_json_str(out, program);
    out.push_str(",\"file\":");
    push_json_str(out, file);
    out.push_str(",\"kind\":");
    push_json_str(out, kind);
    out.push_str(",\"from\":");
    push_json_str(out, from);
    out.push_str(",\"to\":");
    push_json_str(out, to);
    out.push_str(",\"qualifier\":");
    push_json_opt(out, qualifier);
    out.push_str(",\"line\":");
    push_usize(out, line);
    out.push_str(",\"resolution\":");
    push_json_str(out, resolution);
    out.push_str("}\n");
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
) -> Option<&'a ProcNode> {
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

fn push_json_opt(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => push_json_str(out, value),
        None => out.push_str("null"),
    }
}

fn push_json_array(out: &mut String, values: &[String]) {
    out.push('[');
    for (index, value) in values.iter().enumerate() {
        if index != 0 {
            out.push(',');
        }
        push_json_str(out, value);
    }
    out.push(']');
}

fn push_json_str(out: &mut String, input: &str) {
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

const INDEX_GUIDE: &str = r#"# Legible corpus index

This directory contains deterministic, grep-friendly JSONL: one self-contained
JSON object per line. Extraction is conservative static analysis, not full COBOL
compiler semantics. Paths under the indexed root are relative and use `/`.

## Files

- `programs.jsonl`: `program`, `path`, `lines`, `bytes`, `procedures`,
  `unreachable_procedures`, `static_calls`, `dynamic_calls`, `copy_events`,
  `unresolved_copies`.
- `calls.jsonl`: external CALLs with `program`, `file`, `from`, `target`,
  `line`, `dynamic`, `from_reach`. Dynamic targets are `variable:<name>`.
- `copies.jsonl`: COPY events with `name`, `status`, `path_file`, `depth`;
  depth 0 is in program source, positive depth is nested expansion.
- `procedures.jsonl`: sections/paragraphs with `kind`, `line`, `section`,
  `reach`, `terminal`, `unconditional_goto`.
- `edges.jsonl`: intra-program `fallthrough`, `perform`, `perform-thru`, and
  `goto` edges with `resolution`.
- `flows.jsonl`: simple dataflow rows with `op`, `reads`, and `writes`.
  Literal operands are `literal:<value>`.
- `diagnostics.jsonl`: explicit extraction warnings/info; unknowns are not guessed.

## Reach values

`entry` means entry fallthrough reachability, `performed` means PERFORM/GO TO
reachability, `entry+performed` means both, and `none` means no conservative
static path was found. `none` does not prove runtime deadness.

## Queries

```sh
legible --index-dir DIR --index-query summary
legible --index-dir DIR --index-query impact:COPYBOOK
legible --index-dir DIR --index-query closure:PROGRAM
legible --index-dir DIR --index-query callers:TARGET
legible --index-dir DIR --index-query dynamic-calls[:VAR]
legible --index-dir DIR --index-query uncalled[:PREFIX]
```

Repeat `--index-query` to combine queries. Add `--format jsonl` for JSONL
output or `--out FILE` to write the result to a file.
"#;

#[derive(Clone, Debug)]
enum JsonValue {
    Null,
    Bool(bool),
    Number(usize),
    String(String),
    Array(Vec<String>),
}

type JsonObject = HashMap<String, JsonValue>;

struct JsonParser<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            input: text.as_bytes(),
            pos: 0,
        }
    }

    fn object(&mut self) -> Result<JsonObject, String> {
        self.ws();
        self.expect(b'{')?;
        let mut object = HashMap::new();
        self.ws();
        if self.consume(b'}') {
            return Ok(object);
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            self.expect(b':')?;
            let value = self.value()?;
            object.insert(key, value);
            self.ws();
            if self.consume(b'}') {
                break;
            }
            self.expect(b',')?;
        }
        self.ws();
        if self.pos != self.input.len() {
            return Err("trailing data after JSON object".to_string());
        }
        Ok(object)
    }

    fn value(&mut self) -> Result<JsonValue, String> {
        self.ws();
        match self.peek() {
            Some(b'"') => self.string().map(JsonValue::String),
            Some(b'[') => self.array(),
            Some(b't') => {
                self.literal("true")?;
                Ok(JsonValue::Bool(true))
            }
            Some(b'f') => {
                self.literal("false")?;
                Ok(JsonValue::Bool(false))
            }
            Some(b'n') => {
                self.literal("null")?;
                Ok(JsonValue::Null)
            }
            Some(b'0'..=b'9') => self.number(),
            _ => Err(format!("unexpected JSON value at byte {}", self.pos)),
        }
    }

    fn array(&mut self) -> Result<JsonValue, String> {
        self.expect(b'[')?;
        let mut values = Vec::new();
        self.ws();
        if self.consume(b']') {
            return Ok(JsonValue::Array(values));
        }
        loop {
            self.ws();
            values.push(self.string()?);
            self.ws();
            if self.consume(b']') {
                break;
            }
            self.expect(b',')?;
        }
        Ok(JsonValue::Array(values))
    }

    fn number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.input[start..self.pos])
            .map_err(|_| "invalid number".to_string())?;
        text.parse::<usize>()
            .map(JsonValue::Number)
            .map_err(|_| format!("invalid number at byte {start}"))
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        while let Some(byte) = self.peek() {
            self.pos += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escaped = self
                        .peek()
                        .ok_or_else(|| "unterminated escape".to_string())?;
                    self.pos += 1;
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => out.push(self.unicode_escape()?),
                        _ => return Err(format!("bad escape at byte {}", self.pos)),
                    }
                }
                _ => {
                    let start = self.pos - 1;
                    let width = utf8_width(byte).ok_or_else(|| "invalid UTF-8".to_string())?;
                    if start + width > self.input.len() {
                        return Err("truncated UTF-8".to_string());
                    }
                    let end = start + width;
                    let text = std::str::from_utf8(&self.input[start..end])
                        .map_err(|_| "invalid UTF-8".to_string())?;
                    out.push_str(text);
                    self.pos = end;
                }
            }
        }
        Err("unterminated JSON string".to_string())
    }

    fn unicode_escape(&mut self) -> Result<char, String> {
        if self.pos + 4 > self.input.len() {
            return Err("truncated unicode escape".to_string());
        }
        let hex = std::str::from_utf8(&self.input[self.pos..self.pos + 4])
            .map_err(|_| "invalid unicode escape".to_string())?;
        let value =
            u32::from_str_radix(hex, 16).map_err(|_| "invalid unicode escape".to_string())?;
        self.pos += 4;
        char::from_u32(value).ok_or_else(|| "invalid unicode scalar".to_string())
    }

    fn literal(&mut self, value: &str) -> Result<(), String> {
        if self.input[self.pos..].starts_with(value.as_bytes()) {
            self.pos += value.len();
            Ok(())
        } else {
            Err(format!("invalid literal at byte {}", self.pos))
        }
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn consume(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), String> {
        if self.consume(byte) {
            Ok(())
        } else {
            Err(format!("expected '{}' at byte {}", byte as char, self.pos))
        }
    }
}

fn utf8_width(first: u8) -> Option<usize> {
    match first {
        0x00..=0x7f => Some(1),
        0xc2..=0xdf => Some(2),
        0xe0..=0xef => Some(3),
        0xf0..=0xf4 => Some(4),
        _ => None,
    }
}

fn parse_json_object(line: &str) -> Result<JsonObject, String> {
    JsonParser::new(line).object()
}

#[derive(Clone, Debug)]
struct ProgramRow {
    program: String,
    path: String,
    procedures: usize,
    unreachable_procedures: usize,
    static_calls: usize,
    dynamic_calls: usize,
    copy_events: usize,
    unresolved_copies: usize,
}

#[derive(Clone, Debug)]
struct CallRow {
    program: String,
    from: String,
    target: String,
    line: usize,
    dynamic: bool,
    from_reach: Option<String>,
}

#[derive(Clone, Debug)]
struct CopyRow {
    program: String,
    file: String,
    line: usize,
    name: String,
    path_file: Option<String>,
    depth: usize,
}

#[derive(Clone, Debug)]
struct FlowRow {
    program: String,
    from: String,
    op: String,
    line: usize,
    reads: Vec<String>,
    writes: Vec<String>,
}

struct IndexData {
    programs: Vec<ProgramRow>,
    calls: Vec<CallRow>,
    copies: Vec<CopyRow>,
    flows: Vec<FlowRow>,
    diagnostics: usize,
}

impl IndexData {
    fn load(dir: &Path, queries: &[String]) -> Result<Self, String> {
        let need_programs = queries.iter().any(|q| {
            q == "summary"
                || q.starts_with("closure:")
                || q == "uncalled"
                || q.starts_with("uncalled:")
        });
        let need_calls = queries.iter().any(|q| {
            q.starts_with("closure:")
                || q.starts_with("callers:")
                || q == "dynamic-calls"
                || q.starts_with("dynamic-calls:")
                || q == "uncalled"
                || q.starts_with("uncalled:")
        });
        let need_copies = queries.iter().any(|q| q.starts_with("impact:"));
        let need_flows = queries.iter().any(|q| q.starts_with("dynamic-calls:"));
        let need_diagnostics = queries.iter().any(|q| q == "summary");

        // Always verify programs.jsonl exists so an invalid --index-dir fails cleanly.
        let programs_path = dir.join("programs.jsonl");
        if !programs_path.is_file() {
            return Err(format!("{}: not found", programs_path.display()));
        }

        let programs = if need_programs {
            load_jsonl(dir, "programs.jsonl")?
                .iter()
                .map(program_row)
                .collect()
        } else {
            Vec::new()
        };
        let calls: Vec<CallRow> = if need_calls {
            load_jsonl(dir, "calls.jsonl")?
                .iter()
                .map(call_row)
                .collect()
        } else {
            Vec::new()
        };
        let copies = if need_copies {
            load_jsonl(dir, "copies.jsonl")?
                .iter()
                .map(copy_row)
                .collect()
        } else {
            Vec::new()
        };
        let flows = if need_flows {
            load_filtered_move_literal_flows(dir, "flows.jsonl")?
        } else {
            Vec::new()
        };
        let diagnostics = if need_diagnostics {
            count_jsonl_lines(dir, "diagnostics.jsonl")?
        } else {
            0
        };
        Ok(Self {
            programs,
            calls,
            copies,
            flows,
            diagnostics,
        })
    }
}

fn count_jsonl_lines(dir: &Path, name: &str) -> Result<usize, String> {
    let path = dir.join(name);
    let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    Ok(text.lines().filter(|line| !line.trim().is_empty()).count())
}

fn load_filtered_move_literal_flows(dir: &Path, name: &str) -> Result<Vec<FlowRow>, String> {
    let path = dir.join(name);
    let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if !line.contains("\"op\":\"MOVE\"") || !line.contains("\"literal:") {
            continue;
        }
        let obj = parse_json_object(line)
            .map_err(|err| format!("{}:{}: {err}", path.display(), index + 1))?;
        rows.push(flow_row(&obj));
    }
    Ok(rows)
}

fn load_jsonl(dir: &Path, name: &str) -> Result<Vec<JsonObject>, String> {
    let path = dir.join(name);
    let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(
            parse_json_object(line)
                .map_err(|err| format!("{}:{}: {err}", path.display(), index + 1))?,
        );
    }
    Ok(rows)
}

fn string_field(object: &JsonObject, key: &str) -> String {
    match object.get(key) {
        Some(JsonValue::String(value)) => value.clone(),
        _ => String::new(),
    }
}

fn opt_string_field(object: &JsonObject, key: &str) -> Option<String> {
    match object.get(key) {
        Some(JsonValue::String(value)) => Some(value.clone()),
        _ => None,
    }
}

fn number_field(object: &JsonObject, key: &str) -> usize {
    match object.get(key) {
        Some(JsonValue::Number(value)) => *value,
        _ => 0,
    }
}

fn bool_field(object: &JsonObject, key: &str) -> bool {
    matches!(object.get(key), Some(JsonValue::Bool(true)))
}

fn array_field(object: &JsonObject, key: &str) -> Vec<String> {
    match object.get(key) {
        Some(JsonValue::Array(values)) => values.clone(),
        _ => Vec::new(),
    }
}

fn program_row(object: &JsonObject) -> ProgramRow {
    ProgramRow {
        program: string_field(object, "program"),
        path: string_field(object, "path"),
        procedures: number_field(object, "procedures"),
        unreachable_procedures: number_field(object, "unreachable_procedures"),
        static_calls: number_field(object, "static_calls"),
        dynamic_calls: number_field(object, "dynamic_calls"),
        copy_events: number_field(object, "copy_events"),
        unresolved_copies: number_field(object, "unresolved_copies"),
    }
}

fn call_row(object: &JsonObject) -> CallRow {
    CallRow {
        program: string_field(object, "program"),
        from: string_field(object, "from"),
        target: string_field(object, "target"),
        line: number_field(object, "line"),
        dynamic: bool_field(object, "dynamic"),
        from_reach: opt_string_field(object, "from_reach"),
    }
}

fn copy_row(object: &JsonObject) -> CopyRow {
    CopyRow {
        program: string_field(object, "program"),
        file: string_field(object, "file"),
        line: number_field(object, "line"),
        name: string_field(object, "name"),
        path_file: opt_string_field(object, "path_file"),
        depth: number_field(object, "depth"),
    }
}

fn flow_row(object: &JsonObject) -> FlowRow {
    FlowRow {
        program: string_field(object, "program"),
        from: string_field(object, "from"),
        op: string_field(object, "op"),
        line: number_field(object, "line"),
        reads: array_field(object, "reads"),
        writes: array_field(object, "writes"),
    }
}

pub fn validate_index_query(query: &str) -> Result<(), String> {
    if query == "summary"
        || query.starts_with("impact:")
        || query.starts_with("closure:")
        || query.starts_with("callers:")
        || query == "dynamic-calls"
        || query.starts_with("dynamic-calls:")
        || query == "uncalled"
        || query.starts_with("uncalled:")
    {
        if query.ends_with(':') {
            return Err(format!("empty --index-query target in '{query}'"));
        }
        return Ok(());
    }
    Err(format!(
        "unknown --index-query value '{query}'; supported index queries: summary, impact:COPYBOOK, closure:PROGRAM, callers:TARGET, dynamic-calls[:VAR], uncalled[:PREFIX]"
    ))
}

pub fn run_index_queries(dir: &Path, queries: &[String], format: &str) -> Result<String, String> {
    for query in queries {
        validate_index_query(query)?;
    }
    let data = IndexData::load(dir, queries)?;
    let mut out = String::with_capacity(256 * 1024);
    for query in queries {
        if query == "summary" {
            query_summary(&data, query, format, &mut out);
        } else if let Some(target) = query.strip_prefix("impact:") {
            query_impact(&data, query, target, format, &mut out);
        } else if let Some(target) = query.strip_prefix("closure:") {
            query_closure(&data, query, target, format, &mut out);
        } else if let Some(target) = query.strip_prefix("callers:") {
            query_callers(&data, query, target, format, &mut out);
        } else if query == "dynamic-calls" || query.starts_with("dynamic-calls:") {
            let variable = query.strip_prefix("dynamic-calls:");
            query_dynamic_calls(&data, query, variable, format, &mut out);
        } else if query == "uncalled" || query.starts_with("uncalled:") {
            let prefix = query.strip_prefix("uncalled:");
            query_uncalled(&data, query, prefix, format, &mut out);
        }
    }
    Ok(out)
}

fn write_query_header(out: &mut String, query: &str, matches: usize, format: &str) {
    if format == "jsonl" {
        out.push_str("{\"type\":\"query\",\"select\":");
        push_json_str(out, query);
        out.push_str(",\"matches\":");
        push_usize(out, matches);
        out.push_str("}\n");
    } else {
        out.push_str("query select=");
        out.push_str(&atom(query));
        out.push_str(" matches=");
        push_usize(out, matches);
        out.push('\n');
    }
}

fn query_summary(data: &IndexData, query: &str, format: &str, out: &mut String) {
    let programs = data.programs.len();
    let procedures = data
        .programs
        .iter()
        .map(|row| row.procedures)
        .sum::<usize>();
    let unreachable = data
        .programs
        .iter()
        .map(|row| row.unreachable_procedures)
        .sum::<usize>();
    let static_calls = data
        .programs
        .iter()
        .map(|row| row.static_calls)
        .sum::<usize>();
    let dynamic_calls = data
        .programs
        .iter()
        .map(|row| row.dynamic_calls)
        .sum::<usize>();
    let copy_events = data
        .programs
        .iter()
        .map(|row| row.copy_events)
        .sum::<usize>();
    let unresolved = data
        .programs
        .iter()
        .map(|row| row.unresolved_copies)
        .sum::<usize>();
    write_query_header(out, query, 1, format);
    if format == "jsonl" {
        out.push_str("{\"type\":\"summary\",\"programs\":");
        push_usize(out, programs);
        out.push_str(",\"procedures\":");
        push_usize(out, procedures);
        out.push_str(",\"unreachable_procedures\":");
        push_usize(out, unreachable);
        out.push_str(",\"static_calls\":");
        push_usize(out, static_calls);
        out.push_str(",\"dynamic_calls\":");
        push_usize(out, dynamic_calls);
        out.push_str(",\"copy_events\":");
        push_usize(out, copy_events);
        out.push_str(",\"unresolved_copies\":");
        push_usize(out, unresolved);
        out.push_str(",\"diagnostics\":");
        push_usize(out, data.diagnostics);
        out.push_str("}\n");
    } else {
        out.push_str("summary programs=");
        push_usize(out, programs);
        out.push_str(" procedures=");
        push_usize(out, procedures);
        out.push_str(" unreachable_procedures=");
        push_usize(out, unreachable);
        out.push_str(" static_calls=");
        push_usize(out, static_calls);
        out.push_str(" dynamic_calls=");
        push_usize(out, dynamic_calls);
        out.push_str(" copy_events=");
        push_usize(out, copy_events);
        out.push_str(" unresolved_copies=");
        push_usize(out, unresolved);
        out.push_str(" diagnostics=");
        push_usize(out, data.diagnostics);
        out.push('\n');
    }
}

fn copybook_matches(copy: &CopyRow, target: &str) -> bool {
    if copy.name.eq_ignore_ascii_case(target) {
        return true;
    }
    let Some(path) = &copy.path_file else {
        return false;
    };
    let filename = Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let stem = Path::new(path)
        .file_stem()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    filename.eq_ignore_ascii_case(target) || stem.eq_ignore_ascii_case(target)
}

fn query_impact(data: &IndexData, query: &str, target: &str, format: &str, out: &mut String) {
    let mut direct = BTreeSet::new();
    let mut indirect = BTreeSet::new();
    for copy in &data.copies {
        if !copybook_matches(copy, target) {
            continue;
        }
        if copy.depth == 0 {
            direct.insert((copy.program.clone(), copy.file.clone(), copy.line));
        } else {
            let via = Path::new(&copy.file)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| copy.file.clone());
            indirect.insert((copy.program.clone(), via, copy.line, copy.depth));
        }
    }
    write_query_header(out, query, direct.len() + indirect.len(), format);
    let mut direct_programs = BTreeSet::new();
    for (program, file, line) in &direct {
        direct_programs.insert(program.clone());
        if format == "jsonl" {
            out.push_str("{\"type\":\"direct\",\"program\":");
            push_json_str(out, program);
            out.push_str(",\"file\":");
            push_json_str(out, file);
            out.push_str(",\"line\":");
            push_usize(out, *line);
            out.push_str("}\n");
        } else {
            out.push_str("direct program=");
            out.push_str(&atom(program));
            out.push_str(" file=");
            out.push_str(&atom(file));
            out.push_str(" line=");
            push_usize(out, *line);
            out.push('\n');
        }
    }
    let mut indirect_programs = BTreeSet::new();
    for (program, via, line, depth) in &indirect {
        indirect_programs.insert(program.clone());
        if format == "jsonl" {
            out.push_str("{\"type\":\"indirect\",\"program\":");
            push_json_str(out, program);
            out.push_str(",\"via\":");
            push_json_str(out, via);
            out.push_str(",\"line\":");
            push_usize(out, *line);
            out.push_str(",\"depth\":");
            push_usize(out, *depth);
            out.push_str("}\n");
        } else {
            out.push_str("indirect program=");
            out.push_str(&atom(program));
            out.push_str(" via=");
            out.push_str(&atom(via));
            out.push_str(" line=");
            push_usize(out, *line);
            out.push_str(" depth=");
            push_usize(out, *depth);
            out.push('\n');
        }
    }
    let affected = direct_programs
        .union(&indirect_programs)
        .collect::<BTreeSet<_>>()
        .len();
    if format == "jsonl" {
        out.push_str("{\"type\":\"impact-stats\",\"direct_programs\":");
        push_usize(out, direct_programs.len());
        out.push_str(",\"indirect_programs\":");
        push_usize(out, indirect_programs.len());
        out.push_str(",\"affected_programs\":");
        push_usize(out, affected);
        out.push_str("}\n");
    } else {
        out.push_str("impact-stats direct_programs=");
        push_usize(out, direct_programs.len());
        out.push_str(" indirect_programs=");
        push_usize(out, indirect_programs.len());
        out.push_str(" affected_programs=");
        push_usize(out, affected);
        out.push('\n');
    }
}

fn query_closure(data: &IndexData, query: &str, target: &str, format: &str, out: &mut String) {
    let mut programs_by_lower: BTreeMap<String, &ProgramRow> = BTreeMap::new();
    for row in &data.programs {
        programs_by_lower
            .entry(row.program.to_lowercase())
            .or_insert(row);
    }
    let Some(root) = programs_by_lower.get(&target.to_lowercase()) else {
        write_query_header(out, query, 0, format);
        return;
    };

    let mut calls_by_program: HashMap<String, Vec<&CallRow>> = HashMap::new();
    for call in &data.calls {
        calls_by_program
            .entry(call.program.to_lowercase())
            .or_default()
            .push(call);
    }

    let root_lower = root.program.to_lowercase();
    let mut depths: HashMap<String, usize> = HashMap::new();
    let mut queue = VecDeque::new();
    depths.insert(root_lower.clone(), 0);
    queue.push_back(root_lower.clone());
    while let Some(program) = queue.pop_front() {
        let depth = depths[&program];
        if let Some(calls) = calls_by_program.get(&program) {
            for call in calls {
                if call.dynamic {
                    continue;
                }
                let target_lower = call.target.to_lowercase();
                if programs_by_lower.contains_key(&target_lower)
                    && !depths.contains_key(&target_lower)
                {
                    depths.insert(target_lower.clone(), depth + 1);
                    queue.push_back(target_lower);
                }
            }
        }
    }

    let mut reachable = depths
        .iter()
        .filter(|(program, depth)| **depth > 0 && programs_by_lower.contains_key(*program))
        .map(|(program, depth)| {
            (
                *depth,
                programs_by_lower[program].program.clone(),
                programs_by_lower[program].path.clone(),
            )
        })
        .collect::<Vec<_>>();
    reachable.sort();

    let in_scope = depths.keys().collect::<HashSet<_>>();
    let mut external = BTreeSet::new();
    let mut dynamic = Vec::new();
    for program in &in_scope {
        if let Some(calls) = calls_by_program.get(*program) {
            for call in calls {
                if call.dynamic {
                    dynamic.push((
                        call.program.clone(),
                        call.from.clone(),
                        call.target.clone(),
                        call.line,
                    ));
                } else if !programs_by_lower.contains_key(&call.target.to_lowercase()) {
                    external.insert(call.target.clone());
                }
            }
        }
    }
    dynamic.sort();

    write_query_header(out, query, reachable.len(), format);
    for (depth, program, path) in &reachable {
        if format == "jsonl" {
            out.push_str("{\"type\":\"reach-prog\",\"program\":");
            push_json_str(out, program);
            out.push_str(",\"depth\":");
            push_usize(out, *depth);
            out.push_str(",\"path\":");
            push_json_str(out, path);
            out.push_str("}\n");
        } else {
            out.push_str("reach-prog program=");
            out.push_str(&atom(program));
            out.push_str(" depth=");
            push_usize(out, *depth);
            out.push_str(" path=");
            out.push_str(&atom(path));
            out.push('\n');
        }
    }
    for target in &external {
        if format == "jsonl" {
            out.push_str("{\"type\":\"external-target\",\"target\":");
            push_json_str(out, target);
            out.push_str("}\n");
        } else {
            out.push_str("external-target target=");
            out.push_str(&atom(target));
            out.push('\n');
        }
    }
    for (program, from, target, line) in &dynamic {
        if format == "jsonl" {
            out.push_str("{\"type\":\"dynamic-boundary\",\"program\":");
            push_json_str(out, program);
            out.push_str(",\"from\":");
            push_json_str(out, from);
            out.push_str(",\"target\":");
            push_json_str(out, target);
            out.push_str(",\"line\":");
            push_usize(out, *line);
            out.push_str("}\n");
        } else {
            out.push_str("dynamic-boundary program=");
            out.push_str(&atom(program));
            out.push_str(" from=");
            out.push_str(&atom(from));
            out.push_str(" target=");
            out.push_str(&atom(target));
            out.push_str(" line=");
            push_usize(out, *line);
            out.push('\n');
        }
    }
}

fn query_callers(data: &IndexData, query: &str, target: &str, format: &str, out: &mut String) {
    let mut matches = data
        .calls
        .iter()
        .filter(|call| !call.dynamic && call.target.eq_ignore_ascii_case(target))
        .collect::<Vec<_>>();
    matches.sort_by(|a, b| {
        (&a.program, &a.from, a.line, &a.target).cmp(&(&b.program, &b.from, b.line, &b.target))
    });
    write_query_header(out, query, matches.len(), format);
    let mut by_program: BTreeMap<String, Vec<&CallRow>> = BTreeMap::new();
    for call in &matches {
        by_program
            .entry(call.program.clone())
            .or_default()
            .push(call);
        if format == "jsonl" {
            out.push_str("{\"type\":\"caller\",\"program\":");
            push_json_str(out, &call.program);
            out.push_str(",\"from\":");
            push_json_str(out, &call.from);
            out.push_str(",\"from_reach\":");
            push_json_opt(out, call.from_reach.as_deref());
            out.push_str(",\"line\":");
            push_usize(out, call.line);
            out.push_str(",\"target\":");
            push_json_str(out, &call.target);
            out.push_str("}\n");
        } else {
            out.push_str("caller program=");
            out.push_str(&atom(&call.program));
            out.push_str(" from=");
            out.push_str(&atom(&call.from));
            out.push_str(" from_reach=");
            out.push_str(call.from_reach.as_deref().unwrap_or("-"));
            out.push_str(" line=");
            push_usize(out, call.line);
            out.push_str(" target=");
            out.push_str(&atom(&call.target));
            out.push('\n');
        }
    }
    let mut live = 0usize;
    let mut dead_only = 0usize;
    for calls in by_program.values() {
        if calls
            .iter()
            .any(|call| call.from_reach.as_deref() != Some("none"))
        {
            live += 1;
        } else {
            dead_only += 1;
        }
    }
    if format == "jsonl" {
        out.push_str("{\"type\":\"caller-stats\",\"total_calls\":");
        push_usize(out, matches.len());
        out.push_str(",\"live_programs\":");
        push_usize(out, live);
        out.push_str(",\"dead_only_programs\":");
        push_usize(out, dead_only);
        out.push_str("}\n");
    } else {
        out.push_str("caller-stats total_calls=");
        push_usize(out, matches.len());
        out.push_str(" live_programs=");
        push_usize(out, live);
        out.push_str(" dead_only_programs=");
        push_usize(out, dead_only);
        out.push('\n');
    }
}

fn query_dynamic_calls(
    data: &IndexData,
    query: &str,
    variable: Option<&str>,
    format: &str,
    out: &mut String,
) {
    let wanted_target = variable.map(|name| format!("variable:{name}"));
    let mut calls = data
        .calls
        .iter()
        .filter(|call| {
            call.dynamic
                && wanted_target
                    .as_deref()
                    .is_none_or(|target| call.target.eq_ignore_ascii_case(target))
        })
        .collect::<Vec<_>>();
    calls.sort_by(|a, b| {
        (&a.program, &a.from, a.line, &a.target).cmp(&(&b.program, &b.from, b.line, &b.target))
    });

    let mut candidates = BTreeSet::new();
    if let Some(variable) = variable {
        let programs = calls
            .iter()
            .map(|call| call.program.to_lowercase())
            .collect::<HashSet<_>>();
        for flow in &data.flows {
            if !programs.contains(&flow.program.to_lowercase())
                || !flow.op.eq_ignore_ascii_case("MOVE")
            {
                continue;
            }
            if !flow
                .writes
                .iter()
                .any(|write| write.eq_ignore_ascii_case(variable))
            {
                continue;
            }
            for read in &flow.reads {
                if read.len() >= "literal:".len()
                    && read.as_bytes()[.."literal:".len()].eq_ignore_ascii_case(b"literal:")
                {
                    candidates.insert((
                        flow.program.clone(),
                        flow.from.clone(),
                        flow.line,
                        read["literal:".len()..].to_string(),
                    ));
                }
            }
        }
    }

    write_query_header(out, query, calls.len(), format);
    for call in &calls {
        if format == "jsonl" {
            out.push_str("{\"type\":\"dynamic-call\",\"program\":");
            push_json_str(out, &call.program);
            out.push_str(",\"from\":");
            push_json_str(out, &call.from);
            out.push_str(",\"line\":");
            push_usize(out, call.line);
            out.push_str(",\"target\":");
            push_json_str(out, &call.target);
            out.push_str("}\n");
        } else {
            out.push_str("dynamic-call program=");
            out.push_str(&atom(&call.program));
            out.push_str(" from=");
            out.push_str(&atom(&call.from));
            out.push_str(" line=");
            push_usize(out, call.line);
            out.push_str(" target=");
            out.push_str(&atom(&call.target));
            out.push('\n');
        }
    }
    for (program, from, line, value) in &candidates {
        if format == "jsonl" {
            out.push_str("{\"type\":\"candidate-literal\",\"program\":");
            push_json_str(out, program);
            out.push_str(",\"from\":");
            push_json_str(out, from);
            out.push_str(",\"line\":");
            push_usize(out, *line);
            out.push_str(",\"value\":");
            push_json_str(out, value);
            out.push_str("}\n");
        } else {
            out.push_str("candidate-literal program=");
            out.push_str(&atom(program));
            out.push_str(" from=");
            out.push_str(&atom(from));
            out.push_str(" line=");
            push_usize(out, *line);
            out.push_str(" value=");
            out.push_str(&atom(value));
            out.push('\n');
        }
    }
}

fn query_uncalled(
    data: &IndexData,
    query: &str,
    prefix: Option<&str>,
    format: &str,
    out: &mut String,
) {
    let called = data
        .calls
        .iter()
        .filter(|call| !call.dynamic)
        .map(|call| call.target.to_lowercase())
        .collect::<HashSet<_>>();
    let rows = data
        .programs
        .iter()
        .filter(|row| {
            prefix.is_none_or(|prefix| {
                row.program
                    .to_lowercase()
                    .starts_with(&prefix.to_lowercase())
            }) && !called.contains(&row.program.to_lowercase())
        })
        .collect::<Vec<_>>();
    write_query_header(out, query, rows.len(), format);
    for row in rows {
        if format == "jsonl" {
            out.push_str("{\"type\":\"uncalled\",\"program\":");
            push_json_str(out, &row.program);
            out.push_str(",\"path\":");
            push_json_str(out, &row.path);
            out.push_str("}\n");
        } else {
            out.push_str("uncalled program=");
            out.push_str(&atom(&row.program));
            out.push_str(" path=");
            out.push_str(&atom(&row.path));
            out.push('\n');
        }
    }
}
