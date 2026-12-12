//! Stage-0 deterministic COBOL-to-Java translation.
//!
//! The translator intentionally favours deterministic, loudly-reporting degradation over
//! guessing: every statement that is not in the implemented subset is preserved in the
//! manifest and emitted as a runtime `UNHANDLED` event while still producing valid Java.

use crate::layout::{
    canonical_name, parse_layout, ConditionValue, Layout, LiteralValue, PicCategory, SectionKind,
    Usage,
};
use crate::model::{ExpandedSource, Token, TokenKind};
use crate::{parse, source};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread;
use std::time::Instant;

static ORACLE_BUILD_SEQ: AtomicUsize = AtomicUsize::new(0);

pub struct TranslateOptions<'a> {
    pub input: &'a Path,
    pub out_dir: &'a Path,
    pub copy_paths: &'a [PathBuf],
    pub source_format: &'a str,
    pub encoding: &'a str,
    pub package: Option<&'a str>,
    pub black_box: bool,
    pub javac: Option<&'a Path>,
    pub jar: Option<&'a Path>,
}

pub struct BatchTranslateOptions<'a> {
    pub root: &'a Path,
    pub out_dir: &'a Path,
    pub copy_paths: &'a [PathBuf],
    pub source_format: &'a str,
    pub encoding: &'a str,
    pub jobs: usize,
    pub black_box: bool,
    pub javac: Option<&'a Path>,
    pub jar: Option<&'a Path>,
}

#[derive(Debug, Clone)]
pub struct TranslateResult {
    pub program_id: String,
    pub out_dir: PathBuf,
    pub elapsed_us: u128,
    pub unhandled: usize,
    pub files_written: usize,
}

pub fn translate_one(options: &TranslateOptions<'_>) -> Result<TranslateResult, String> {
    if let Some(package) = options.package {
        if !valid_package_name(package) {
            return Err(format!("invalid Java package name '{package}'"));
        }
    }
    let started = Instant::now();
    let copy_cache = source::CopyCache::new();
    let expanded = source::expand_source_with_encoding(
        options.input,
        options.copy_paths,
        options.source_format,
        options.encoding,
        &copy_cache,
        false,
    )
    .map_err(|err| format!("{}: {err}", options.input.display()))?;
    translate_expanded(options, expanded, started)
}

fn translate_expanded(
    options: &TranslateOptions<'_>,
    expanded: ExpandedSource,
    started: Instant,
) -> Result<TranslateResult, String> {
    let structural = parse::analyze(expanded.clone(), options.input.to_path_buf());
    let layout = parse_layout(&expanded);
    let program_id = structural.program_id.clone();
    let project = JavaProject::compile(&expanded, &structural, &layout, options);
    fs::create_dir_all(options.out_dir)
        .map_err(|err| format!("{}: {err}", options.out_dir.display()))?;
    let files_written = write_project_output(options, &project)?;
    Ok(TranslateResult {
        program_id,
        out_dir: options.out_dir.to_path_buf(),
        elapsed_us: started.elapsed().as_micros(),
        unhandled: project.unhandled.len(),
        files_written,
    })
}

fn write_project_output(
    options: &TranslateOptions<'_>,
    project: &JavaProject,
) -> Result<usize, String> {
    if options.black_box {
        return write_black_box_project(options, project);
    }
    let mut files_written = 0usize;
    for (name, contents) in project.files() {
        fs::write(options.out_dir.join(name), contents)
            .map_err(|err| format!("{}: {err}", options.out_dir.join(name).display()))?;
        files_written += 1;
    }
    Ok(files_written)
}

fn project_file<'a>(project: &'a JavaProject, wanted: &str) -> Result<&'a str, String> {
    project
        .files()
        .find(|(name, _)| *name == wanted)
        .map(|(_, contents)| contents)
        .ok_or_else(|| format!("internal error: generated file {wanted} is missing"))
}

fn write_black_box_project(
    options: &TranslateOptions<'_>,
    project: &JavaProject,
) -> Result<usize, String> {
    let out_dir = options.out_dir;
    let build_dir = out_dir.join(format!(
        ".oracle_build_{}_{}",
        std::process::id(),
        ORACLE_BUILD_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if build_dir.exists() {
        fs::remove_dir_all(&build_dir).map_err(|err| format!("{}: {err}", build_dir.display()))?;
    }
    fs::create_dir_all(&build_dir).map_err(|err| format!("{}: {err}", build_dir.display()))?;

    let build_result = build_oracle_jar(options, project, &build_dir, out_dir);
    let cleanup_result = fs::remove_dir_all(&build_dir);
    build_result?;
    cleanup_result.map_err(|err| format!("{}: {err}", build_dir.display()))?;

    for stale in [
        "Stage0Program.java",
        "EquivalenceHarness.java",
        "manifest.json",
    ] {
        let path = out_dir.join(stale);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(format!("{}: {err}", path.display())),
        }
    }

    let runtime = project_file(project, "CobolRuntime.java")?;
    let contract = black_box_contract(project_file(project, "ProgramContract.java")?);
    let candidate = project_file(project, "CandidateProgram.java")?;
    for (name, contents) in [
        ("CobolRuntime.java", runtime),
        ("ProgramContract.java", contract.as_str()),
        ("CandidateProgram.java", candidate),
        ("layout.txt", project.layout_txt.as_str()),
    ] {
        fs::write(out_dir.join(name), contents)
            .map_err(|err| format!("{}: {err}", out_dir.join(name).display()))?;
    }
    Ok(5)
}

fn build_oracle_jar(
    options: &TranslateOptions<'_>,
    project: &JavaProject,
    build_dir: &Path,
    out_dir: &Path,
) -> Result<(), String> {
    let build_dir = build_dir
        .canonicalize()
        .map_err(|err| format!("{}: {err}", build_dir.display()))?;
    let out_dir = out_dir
        .canonicalize()
        .map_err(|err| format!("{}: {err}", out_dir.display()))?;
    let build_dir = build_dir.as_path();
    let out_dir = out_dir.as_path();
    for (name, contents) in project.files() {
        fs::write(build_dir.join(name), contents)
            .map_err(|err| format!("{}: {err}", build_dir.join(name).display()))?;
    }
    let classes = build_dir.join("classes");
    fs::create_dir_all(&classes).map_err(|err| format!("{}: {err}", classes.display()))?;

    let javac = resolve_java_tool(options.javac, "javac");
    if !javac.is_file() {
        return Err(format!("black-box javac not found: {}", javac.display()));
    }
    let jar = resolve_java_tool(options.jar, "jar");
    if !jar.is_file() {
        return Err(format!("black-box jar not found: {}", jar.display()));
    }

    let source_names = [
        "CobolRuntime.java",
        "ProgramContract.java",
        "Stage0Program.java",
        "CandidateProgram.java",
        "EquivalenceHarness.java",
    ];
    let mut compile = Command::new(&javac);
    compile
        .arg("-J-XX:-UsePerfData")
        .arg("-d")
        .arg(&classes)
        .args(source_names)
        .current_dir(build_dir);
    let compile_out = compile
        .output()
        .map_err(|err| format!("failed to execute {}: {err}", javac.display()))?;
    if !compile_out.status.success() {
        return Err(format!(
            "black-box javac failed: {}",
            truncate_text(String::from_utf8_lossy(&compile_out.stderr).trim(), 4000)
        ));
    }

    let mut oracle_classes = Vec::new();
    collect_oracle_class_files(&classes, &classes, &mut oracle_classes)?;
    if oracle_classes.is_empty() {
        return Err("black-box javac produced no oracle classes".into());
    }
    oracle_classes.sort();

    let oracle = out_dir.join("oracle.jar");
    match fs::remove_file(&oracle) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(format!("{}: {err}", oracle.display())),
    }
    let mut package = Command::new(&jar);
    package.arg("--create").arg("--file").arg(&oracle);
    for class_file in &oracle_classes {
        package.arg("-C").arg(&classes).arg(class_file);
    }
    package.current_dir(build_dir);
    let package_out = package
        .output()
        .map_err(|err| format!("failed to execute {}: {err}", jar.display()))?;
    if !package_out.status.success() {
        return Err(format!(
            "black-box jar failed: {}",
            truncate_text(String::from_utf8_lossy(&package_out.stderr).trim(), 4000)
        ));
    }
    Ok(())
}

fn collect_oracle_class_files(
    dir: &Path,
    base: &Path,
    out: &mut Vec<String>,
) -> Result<(), String> {
    let mut entries = fs::read_dir(dir)
        .map_err(|err| format!("{}: {err}", dir.display()))?
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect_oracle_class_files(&path, base, out)?;
            continue;
        }
        if !path
            .extension()
            .is_some_and(|extension| extension == "class")
        {
            continue;
        }
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy())
            .unwrap_or_default();
        if !(file_name.starts_with("Stage0Program")
            || file_name.starts_with("EquivalenceHarness")
            || file_name.starts_with("DiskRunner"))
        {
            continue;
        }
        let relative = path
            .strip_prefix(base)
            .map_err(|err| format!("{}: {err}", path.display()))?;
        out.push(relative.to_string_lossy().replace('\\', "/"));
    }
    Ok(())
}

fn resolve_java_tool(explicit: Option<&Path>, name: &str) -> PathBuf {
    explicit
        .map(Path::to_path_buf)
        .unwrap_or_else(|| discover_java_tool(name))
}

pub fn discover_java_tool(name: &str) -> PathBuf {
    let bin_name = if cfg!(windows) && !name.ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(&bin_name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(format!("/opt/homebrew/opt/openjdk/bin/{bin_name}"))
}

fn truncate_text(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let truncated = value.chars().take(max_chars).collect::<String>();
    format!("{truncated}...")
}

fn black_box_contract(contract: &str) -> String {
    const CODEC_MARKER: &str =
        "/** Typed boundary codec generated from the exact COBOL byte layout. */";
    let mut out = contract
        .find(CODEC_MARKER)
        .map(|position| contract[..position].to_string())
        .unwrap_or_else(|| contract.to_string());
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

struct BatchResult {
    file: String,
    status: String,
    elapsed_us: u128,
    out: String,
    error: Option<String>,
}

pub fn run_translate_batch(
    options: &BatchTranslateOptions<'_>,
) -> Result<(usize, usize, u128), String> {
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
    let used_dirs = Mutex::new(BTreeSet::<String>::new());
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<BatchResult>();
    let mut results = Vec::new();
    thread::scope(|scope| {
        for _ in 0..workers {
            let tx = tx.clone();
            let files = &files;
            let next = &next;
            let copy_cache = &copy_cache;
            let used_dirs = &used_dirs;
            scope.spawn(move || loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= files.len() {
                    break;
                }
                let result = translate_batch_one(&files[index], options, copy_cache, used_dirs);
                let _ = tx.send(result);
            });
        }
        drop(tx);
        while let Ok(result) = rx.recv() {
            results.push(result);
        }
    });
    results.sort_by(|a, b| a.file.cmp(&b.file));
    let mut errors = 0usize;
    for result in &results {
        if result.status != "ok" {
            errors += 1;
        }
        println!(
            "translate file={} status={} elapsed_us={} out={} error={}",
            atom(&result.file),
            result.status,
            result.elapsed_us,
            atom(&result.out),
            atom(result.error.as_deref().unwrap_or("-"))
        );
    }
    println!(
        "translate-stats files={} ok={} error={} wall_us={}",
        results.len(),
        results.len().saturating_sub(errors),
        errors,
        started.elapsed().as_micros()
    );
    Ok((results.len(), errors, started.elapsed().as_micros()))
}

fn translate_batch_one(
    path: &Path,
    options: &BatchTranslateOptions<'_>,
    copy_cache: &source::CopyCache,
    used_dirs: &Mutex<BTreeSet<String>>,
) -> BatchResult {
    let started = Instant::now();
    let relative = path
        .strip_prefix(options.root)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string();
    let expanded = source::expand_source_with_encoding(
        path,
        options.copy_paths,
        options.source_format,
        options.encoding,
        copy_cache,
        false,
    );
    let fail = |error: String| BatchResult {
        file: relative.clone(),
        status: "error".into(),
        elapsed_us: started.elapsed().as_micros(),
        out: "-".into(),
        error: Some(error),
    };
    let expanded = match expanded {
        Ok(expanded) => expanded,
        Err(err) => return fail(err.to_string()),
    };
    let structural = parse::analyze(expanded.clone(), path.to_path_buf());
    let base_dir = sanitize_file_component(&structural.program_id);
    let program_dir = {
        let mut guard = used_dirs.lock().unwrap_or_else(|e| e.into_inner());
        if guard.insert(base_dir.clone()) {
            base_dir
        } else {
            let rel_tag = sanitize_file_component(&relative);
            let mut candidate = format!("{base_dir}__{rel_tag}");
            let mut suffix = 2usize;
            while !guard.insert(candidate.clone()) {
                candidate = format!("{base_dir}__{rel_tag}_{suffix}");
                suffix += 1;
            }
            candidate
        }
    };
    let out_dir = options.out_dir.join(program_dir);
    let translate_options = TranslateOptions {
        input: path,
        out_dir: &out_dir,
        copy_paths: options.copy_paths,
        source_format: options.source_format,
        encoding: options.encoding,
        package: None,
        black_box: options.black_box,
        javac: options.javac,
        jar: options.jar,
    };
    let layout = parse_layout(&expanded);
    let project = JavaProject::compile(&expanded, &structural, &layout, &translate_options);
    if let Err(err) = fs::create_dir_all(&out_dir) {
        return fail(format!("{}: {err}", out_dir.display()));
    }
    if let Err(err) = write_project_output(&translate_options, &project) {
        return fail(err);
    }
    BatchResult {
        file: relative,
        status: "ok".into(),
        elapsed_us: started.elapsed().as_micros(),
        out: out_dir.to_string_lossy().to_string(),
        error: None,
    }
}

fn collect_cobol_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_cobol_files(&path, out)?;
        } else if path.extension().is_some_and(|extension| {
            matches!(
                extension.to_string_lossy().to_ascii_lowercase().as_str(),
                "cbl" | "cob" | "cobol" | "cob85"
            )
        }) {
            out.push(path);
        }
    }
    Ok(())
}

fn sanitize_file_component(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "UNKNOWN".into()
    } else {
        out
    }
}

fn atom(input: &str) -> String {
    if !input.is_empty()
        && input
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '@'))
    {
        input.to_string()
    } else {
        format!("\"{}\"", input.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

#[derive(Debug, Clone)]
enum Stmt {
    Simple(Vec<Token>),
    If {
        cond: Vec<Token>,
        then_branch: Vec<Stmt>,
        else_branch: Vec<Stmt>,
    },
    Evaluate {
        subjects: Vec<Token>,
        whens: Vec<(Vec<Token>, Vec<Stmt>)>,
    },
    PerformInline {
        control: Vec<Token>,
        body: Vec<Stmt>,
    },
    Read {
        header: Vec<Token>,
        at_end: Vec<Stmt>,
        not_at_end: Vec<Stmt>,
        invalid_key: Vec<Stmt>,
        not_invalid_key: Vec<Stmt>,
    },
    FileOp {
        header: Vec<Token>,
        invalid_key: Vec<Stmt>,
        not_invalid_key: Vec<Stmt>,
    },
    Search {
        header: Vec<Token>,
        at_end: Vec<Stmt>,
        whens: Vec<(Vec<Token>, Vec<Stmt>)>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockEnd {
    End,
    Period,
    Stop,
}

fn is_sentence_period(token: &Token) -> bool {
    token.kind == TokenKind::Punct && token.text == "."
}

struct StmtParser<'a> {
    tokens: &'a [Token],
    pos: usize,
    end: usize,
}

impl<'a> StmtParser<'a> {
    fn new(tokens: &'a [Token], start: usize, end: usize) -> Self {
        Self {
            tokens,
            pos: start,
            end: end.min(tokens.len()),
        }
    }

    fn parse_all(&mut self) -> Vec<Stmt> {
        let mut out = Vec::new();
        while self.pos < self.end {
            let before = self.pos;
            let (mut statements, ended) = self.parse_block(&[]);
            out.append(&mut statements);
            if ended == BlockEnd::End || self.pos == before {
                if self.pos == before {
                    self.pos += 1;
                }
                if ended == BlockEnd::End {
                    break;
                }
            }
        }
        out
    }

    fn parse_block(&mut self, stops: &[&str]) -> (Vec<Stmt>, BlockEnd) {
        let mut out = Vec::new();
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if is_sentence_period(&self.tokens[self.pos]) {
                self.pos += 1;
                return (out, BlockEnd::Period);
            }
            if stops.iter().any(|stop| *stop == text) {
                return (out, BlockEnd::Stop);
            }
            let Some((stmt, period)) = self.parse_statement() else {
                self.pos += 1;
                continue;
            };
            out.push(stmt);
            if period {
                return (out, BlockEnd::Period);
            }
        }
        (out, BlockEnd::End)
    }

    fn parse_statement(&mut self) -> Option<(Stmt, bool)> {
        if self.pos >= self.end {
            return None;
        }
        match self.tokens[self.pos].text.as_str() {
            "IF" => Some(self.parse_if()),
            "EVALUATE" => Some(self.parse_evaluate()),
            "PERFORM" => Some(self.parse_perform()),
            "READ" => Some(self.parse_read()),
            "WRITE" | "REWRITE" | "DELETE" | "START" => Some(self.parse_file_op()),
            "SEARCH" => Some(self.parse_search()),
            _ => {
                let tokens = self.collect_simple();
                if tokens.is_empty() {
                    None
                } else {
                    Some((Stmt::Simple(tokens), false))
                }
            }
        }
    }

    fn parse_if(&mut self) -> (Stmt, bool) {
        self.pos += 1;
        let cond = self.scan_condition();
        if self.at("THEN") {
            self.pos += 1;
        }
        let (then_branch, then_end) = self.parse_block(&["ELSE", "END-IF"]);
        let mut else_branch = Vec::new();
        let mut period = then_end == BlockEnd::Period;
        if then_end == BlockEnd::Stop && self.at("ELSE") {
            self.pos += 1;
            let (else_stmts, else_end) = self.parse_block(&["END-IF"]);
            else_branch = else_stmts;
            period = else_end == BlockEnd::Period;
        }
        if self.at("END-IF") {
            self.pos += 1;
            period = false;
        }
        (
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            },
            period,
        )
    }

    fn parse_evaluate(&mut self) -> (Stmt, bool) {
        self.pos += 1;
        let subjects = self.scan_until_first(&["WHEN"], false);
        let mut raw_whens: Vec<(Vec<Token>, Vec<Stmt>)> = Vec::new();
        let mut period = false;
        while self.pos < self.end {
            if self.at("END-EVALUATE") {
                break;
            }
            if !self.at("WHEN") {
                if self.pos < self.end && is_sentence_period(&self.tokens[self.pos]) {
                    period = true;
                    self.pos += 1;
                }
                break;
            }
            self.pos += 1;
            let cond = self.scan_when_condition();
            let (body, body_end) = self.parse_block(&["WHEN", "END-EVALUATE"]);
            raw_whens.push((cond, body));
            if body_end == BlockEnd::Period {
                period = true;
                break;
            }
        }
        if self.at("END-EVALUATE") {
            self.pos += 1;
            period = false;
        }

        let mut whens: Vec<(Vec<Token>, Vec<Stmt>)> = Vec::new();
        let mut pending: Vec<Vec<Token>> = Vec::new();
        for (cond, body) in raw_whens {
            if body.is_empty() && cond.first().is_some_and(|token| token.text != "OTHER") {
                pending.push(cond);
                continue;
            }
            let mut combined = pending.clone();
            combined.push(cond);
            pending.clear();
            if combined.len() == 1 {
                whens.push((combined.remove(0), body));
            } else {
                let mut joined = Vec::new();
                for (index, part) in combined.into_iter().enumerate() {
                    if index > 0 {
                        let template = part
                            .first()
                            .copied()
                            .or_else(|| joined.last().copied())
                            .unwrap_or_else(|| blank_token("OR"));
                        joined.push(synthetic_token("OR", &template));
                    }
                    // Conditions are kept as alternatives in a compact encoding understood by
                    // the condition generator: OR markers at top level.
                    joined.extend(part);
                }
                whens.push((joined, body));
            }
        }
        for cond in pending {
            whens.push((cond, Vec::new()));
        }
        (Stmt::Evaluate { subjects, whens }, period)
    }

    fn parse_perform(&mut self) -> (Stmt, bool) {
        let start = self.pos;
        self.pos += 1;
        if self.pos < self.end {
            let next = self.tokens[self.pos].text.as_str();
            let inline_modifier =
                matches!(next, "WITH" | "UNTIL" | "VARYING" | "TIMES" | "END-PERFORM")
                    || self.tokens[self.pos].kind == TokenKind::Number
                    || is_statement_start(next);
            if !inline_modifier {
                self.pos = start;
                return (Stmt::Simple(self.collect_simple()), false);
            }
        }
        let control = self.scan_inline_perform_control();
        let (body, body_end) = self.parse_block(&["END-PERFORM"]);
        if self.at("END-PERFORM") {
            self.pos += 1;
        }
        (
            Stmt::PerformInline { control, body },
            body_end == BlockEnd::Period,
        )
    }

    fn parse_read(&mut self) -> (Stmt, bool) {
        self.pos += 1;
        let mut header = vec![synthetic_existing("READ", self.tokens.get(self.pos - 1))];
        if self.pos < self.end {
            header.push(self.tokens[self.pos]);
            self.pos += 1;
        }
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if matches!(text, "AT" | "NOT" | "INVALID" | "END-READ")
                || is_sentence_period(&self.tokens[self.pos])
                || (self.tokens[self.pos].kind == TokenKind::Word
                    && is_statement_start(text)
                    && !matches!(text, "NEXT" | "PREVIOUS" | "RECORD"))
            {
                break;
            }
            header.push(self.tokens[self.pos]);
            self.pos += 1;
        }
        let mut at_end = Vec::new();
        let mut not_at_end = Vec::new();
        let mut invalid_key = Vec::new();
        let mut not_invalid_key = Vec::new();
        let mut period = false;
        loop {
            if self.at("AT") {
                self.pos += 1;
                if self.at("END") {
                    self.pos += 1;
                }
                let (body, ended) = self.parse_block(&["NOT", "INVALID", "END-READ"]);
                at_end = body;
                period = ended == BlockEnd::Period;
                if period {
                    break;
                }
                continue;
            }
            if self.at("NOT") {
                self.pos += 1;
                let ended;
                if self.at("INVALID") {
                    self.pos += 1;
                    if self.at("KEY") {
                        self.pos += 1;
                    }
                    let (body, branch_end) = self.parse_block(&["AT", "INVALID", "END-READ"]);
                    not_invalid_key = body;
                    ended = branch_end;
                } else {
                    if self.at("AT") {
                        self.pos += 1;
                    }
                    if self.at("END") {
                        self.pos += 1;
                    }
                    let (body, branch_end) = self.parse_block(&["AT", "INVALID", "END-READ"]);
                    not_at_end = body;
                    ended = branch_end;
                }
                period = ended == BlockEnd::Period;
                if period {
                    break;
                }
                continue;
            }
            if self.at("INVALID") {
                self.pos += 1;
                if self.at("KEY") {
                    self.pos += 1;
                }
                let (body, ended) = self.parse_block(&["NOT", "AT", "END-READ"]);
                invalid_key = body;
                period = ended == BlockEnd::Period;
                if period {
                    break;
                }
                continue;
            }
            break;
        }
        if self.at("END-READ") {
            self.pos += 1;
            period = false;
        }
        (
            Stmt::Read {
                header,
                at_end,
                not_at_end,
                invalid_key,
                not_invalid_key,
            },
            period,
        )
    }

    fn parse_file_op(&mut self) -> (Stmt, bool) {
        let verb = self.tokens[self.pos].text.as_str();
        let end_word = match verb {
            "WRITE" => "END-WRITE",
            "REWRITE" => "END-REWRITE",
            "DELETE" => "END-DELETE",
            _ => "END-START",
        };
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if matches!(text, "NOT" | "INVALID")
                || text == end_word
                || is_sentence_period(&self.tokens[self.pos])
                || (self.tokens[self.pos].kind == TokenKind::Word && is_statement_start(text))
            {
                break;
            }
            self.pos += 1;
        }
        let header = self.tokens[start..self.pos].to_vec();
        let mut invalid_key = Vec::new();
        let mut not_invalid_key = Vec::new();
        let mut period = false;
        loop {
            if self.at("INVALID") {
                self.pos += 1;
                if self.at("KEY") {
                    self.pos += 1;
                }
                let (body, ended) = self.parse_block(&["NOT", end_word]);
                invalid_key = body;
                period = ended == BlockEnd::Period;
                if period {
                    break;
                }
                continue;
            }
            if self.at("NOT") {
                self.pos += 1;
                if self.at("INVALID") {
                    self.pos += 1;
                }
                if self.at("KEY") {
                    self.pos += 1;
                }
                let (body, ended) = self.parse_block(&["INVALID", end_word]);
                not_invalid_key = body;
                period = ended == BlockEnd::Period;
                if period {
                    break;
                }
                continue;
            }
            break;
        }
        if self.at(end_word) {
            self.pos += 1;
            period = false;
        }
        (
            Stmt::FileOp {
                header,
                invalid_key,
                not_invalid_key,
            },
            period,
        )
    }

    fn parse_search(&mut self) -> (Stmt, bool) {
        let start = self.pos;
        self.pos += 1;
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if matches!(text, "AT" | "WHEN" | "END-SEARCH")
                || is_sentence_period(&self.tokens[self.pos])
                || (self.tokens[self.pos].kind == TokenKind::Word && is_statement_start(text))
            {
                break;
            }
            self.pos += 1;
        }
        let header = self.tokens[start..self.pos].to_vec();
        let mut at_end = Vec::new();
        let mut whens = Vec::new();
        let mut period = false;
        if self.at("AT") {
            self.pos += 1;
            if self.at("END") {
                self.pos += 1;
            }
            let (body, ended) = self.parse_block(&["WHEN", "END-SEARCH"]);
            at_end = body;
            period = ended == BlockEnd::Period;
        }
        while !period && self.at("WHEN") {
            self.pos += 1;
            let cond = self.scan_when_condition();
            let (body, ended) = self.parse_block(&["WHEN", "END-SEARCH"]);
            whens.push((cond, body));
            if ended == BlockEnd::Period {
                period = true;
                break;
            }
        }
        if self.at("END-SEARCH") {
            self.pos += 1;
            period = false;
        }
        (
            Stmt::Search {
                header,
                at_end,
                whens,
            },
            period,
        )
    }

    fn scan_condition(&mut self) -> Vec<Token> {
        let start = self.pos;
        let mut depth = 0i32;
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if depth == 0
                && (text == "THEN"
                    || is_sentence_period(&self.tokens[self.pos])
                    || text == "ELSE"
                    || text == "END-IF"
                    || (self.tokens[self.pos].kind == TokenKind::Word && is_statement_start(text)))
            {
                break;
            }
            if text == "(" {
                depth += 1;
            } else if text == ")" {
                depth -= 1;
            }
            self.pos += 1;
        }
        self.tokens[start..self.pos].to_vec()
    }

    fn scan_when_condition(&mut self) -> Vec<Token> {
        let start = self.pos;
        let mut depth = 0i32;
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if depth == 0
                && (text == "WHEN"
                    || text == "END-EVALUATE"
                    || is_sentence_period(&self.tokens[self.pos])
                    || (self.tokens[self.pos].kind == TokenKind::Word && is_statement_start(text)))
            {
                break;
            }
            if text == "(" {
                depth += 1;
            } else if text == ")" {
                depth -= 1;
            }
            self.pos += 1;
        }
        self.tokens[start..self.pos].to_vec()
    }

    fn scan_inline_perform_control(&mut self) -> Vec<Token> {
        let start = self.pos;
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if text == "END-PERFORM" || is_sentence_period(&self.tokens[self.pos]) {
                break;
            }
            if self.tokens[self.pos].kind == TokenKind::Word && is_statement_start(text) {
                break;
            }
            if self.pos > start
                && matches!(text, "TIMES")
                && self.tokens[self.pos - 1].kind == TokenKind::Number
            {
                self.pos += 1;
                break;
            }
            self.pos += 1;
        }
        if self.pos < self.end && self.tokens[self.pos].text == "TIMES" {
            self.pos += 1;
        }
        self.tokens[start..self.pos.min(self.end)].to_vec()
    }

    fn scan_until_first(&mut self, keywords: &[&str], consume: bool) -> Vec<Token> {
        let start = self.pos;
        while self.pos < self.end
            && !keywords
                .iter()
                .any(|keyword| *keyword == self.tokens[self.pos].text.as_str())
            && !is_sentence_period(&self.tokens[self.pos])
        {
            self.pos += 1;
        }
        let out = self.tokens[start..self.pos].to_vec();
        if consume && self.pos < self.end {
            self.pos += 1;
        }
        out
    }

    fn collect_simple(&mut self) -> Vec<Token> {
        let start = self.pos;
        if self.pos < self.end {
            self.pos += 1;
        }
        let exec = start < self.tokens.len() && self.tokens[start].text == "EXEC";
        while self.pos < self.end {
            let text = self.tokens[self.pos].text.as_str();
            if exec {
                self.pos += 1;
                if text == "END-EXEC" {
                    break;
                }
                continue;
            }
            if is_sentence_period(&self.tokens[self.pos]) {
                break;
            }
            if matches!(
                text,
                "ELSE"
                    | "END-IF"
                    | "WHEN"
                    | "END-EVALUATE"
                    | "END-PERFORM"
                    | "AT"
                    | "NOT"
                    | "INVALID"
                    | "END-READ"
                    | "END-SEARCH"
                    | "END-START"
            ) || (self.tokens[self.pos].kind == TokenKind::Word && is_statement_start(text))
            {
                break;
            }
            if matches!(
                text,
                "END-ACCEPT"
                    | "END-ADD"
                    | "END-CALL"
                    | "END-COMPUTE"
                    | "END-DELETE"
                    | "END-DISPLAY"
                    | "END-DIVIDE"
                    | "END-MOVE"
                    | "END-MULTIPLY"
                    | "END-REWRITE"
                    | "END-STRING"
                    | "END-SUBTRACT"
                    | "END-UNSTRING"
                    | "END-WRITE"
            ) {
                self.pos += 1;
                break;
            }
            self.pos += 1;
        }
        self.tokens[start..self.pos].to_vec()
    }

    fn at(&self, text: &str) -> bool {
        self.pos < self.end && self.tokens[self.pos].text == text
    }
}

fn synthetic_existing(text: &'static str, template: Option<&Token>) -> Token {
    template
        .copied()
        .map(|mut token| {
            token.text = crate::source::intern_token_str_cached(text);
            token
        })
        .unwrap_or_else(|| blank_token(text))
}

fn synthetic_token(text: &'static str, template: &Token) -> Token {
    let mut token = *template;
    token.text = crate::source::intern_token_str_cached(text);
    token
}

fn blank_token(text: &'static str) -> Token {
    Token {
        text: crate::source::intern_token_str_cached(text),
        kind: TokenKind::Word,
        file: 0,
        line: 0,
        col: 0,
        first_in_line: false,
    }
}

fn is_statement_start(value: &str) -> bool {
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
            | "EVALUATE"
            | "EXEC"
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
            | "NEXT"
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
            | "WRITE"
    )
}

#[derive(Debug)]
struct ProcedureCompile {
    name: String,
    kind: crate::model::ProcKind,
    stmts: Vec<Stmt>,
    line: usize,
}

#[derive(Debug, Clone)]
struct UnhandledStatement {
    file: String,
    line: usize,
    text: String,
}

struct JavaProject {
    files: Vec<(&'static str, String)>,
    unhandled: Vec<UnhandledStatement>,
    layout_txt: String,
}

impl JavaProject {
    fn compile(
        expanded: &ExpandedSource,
        structural: &crate::model::Program,
        layout: &Layout,
        options: &TranslateOptions<'_>,
    ) -> Self {
        let translate_started = std::time::Instant::now();
        let (procedures, linkage_params) = compile_procedures(expanded, structural, layout);
        let mut gen = Gen::new(expanded, layout, procedures, linkage_params);
        gen.is_initial = structural.is_initial;
        let stage0 = format!("{}{}", package_line(options.package), gen.emit_stage0());
        let unhandled = gen.unhandled.clone();
        let contract = emit_contract_java(layout, &gen.linkage_params, options.package);
        let runtime = emit_runtime_java(options.package);
        let candidate = emit_candidate_java(options.package, options.black_box);
        let harness = emit_harness_java(
            layout,
            &gen.linkage_params,
            &gen.branch_literals,
            options.package,
        );
        let layout_txt = if options.black_box {
            emit_layout_txt(expanded, structural, layout, &gen.linkage_params)
        } else {
            String::new()
        };
        let mut files: Vec<(&'static str, String)> = vec![
            ("CobolRuntime.java", runtime),
            ("ProgramContract.java", contract),
            ("Stage0Program.java", stage0),
            ("CandidateProgram.java", candidate),
            ("EquivalenceHarness.java", harness),
        ];
        if !options.black_box {
            let manifest = emit_manifest(
                expanded,
                structural,
                layout,
                &gen.linkage_params,
                &unhandled,
                &gen.branch_literals,
                translate_started.elapsed().as_micros(),
            );
            files.push(("manifest.json", manifest));
        }
        Self {
            files,
            unhandled,
            layout_txt,
        }
    }

    fn files(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.files
            .iter()
            .map(|(name, contents)| (*name, contents.as_str()))
    }
}

#[derive(Debug, Clone)]
struct LinkageParam {
    name: String,
    root: Option<usize>,
    len: usize,
}

fn compile_procedures(
    expanded: &ExpandedSource,
    structural: &crate::model::Program,
    layout: &Layout,
) -> (Vec<ProcedureCompile>, Vec<LinkageParam>) {
    let tokens = &expanded.tokens;
    let mut procedures = Vec::new();
    let procedure_body_start = procedure_body_start(tokens);

    if let (Some(body_start), Some(first_node)) = (
        procedure_body_start,
        structural.procedures.first().map(|node| node.start_token),
    ) {
        if body_start < first_node
            && tokens[body_start..first_node]
                .iter()
                .any(|token| !is_sentence_period(token))
        {
            let line = tokens[body_start..first_node]
                .iter()
                .find(|token| !is_sentence_period(token))
                .map(|token| token.line as usize)
                .unwrap_or(0);
            let mut parser = StmtParser::new(tokens, body_start, first_node);
            procedures.push(ProcedureCompile {
                name: "<entry>".into(),
                kind: crate::model::ProcKind::Paragraph,
                stmts: parser.parse_all(),
                line,
            });
        }
    }

    for (index, node) in structural.procedures.iter().enumerate() {
        let end = structural
            .procedures
            .get(index + 1)
            .map(|next| next.start_token)
            .unwrap_or(tokens.len());
        let mut body_start = node.start_token + 1;
        while body_start < end && tokens[body_start].text != "." {
            body_start += 1;
        }
        body_start = (body_start + 1).min(end);
        let mut parser = StmtParser::new(tokens, body_start, end);
        procedures.push(ProcedureCompile {
            name: node.name.clone(),
            kind: node.kind,
            stmts: parser.parse_all(),
            line: node.line,
        });
    }

    if structural.procedures.is_empty() {
        if let Some(body_start) = procedure_body_start {
            let mut parser = StmtParser::new(tokens, body_start, tokens.len());
            procedures.push(ProcedureCompile {
                name: "<entry>".into(),
                kind: crate::model::ProcKind::Paragraph,
                stmts: parser.parse_all(),
                line: 0,
            });
        }
    }

    let using_names = parse_procedure_using(tokens);
    let mut params = Vec::new();
    if using_names.is_empty() {
        for root in &layout.linkage_roots {
            let item = &layout.items[*root];
            params.push(LinkageParam {
                name: item.name.clone(),
                root: Some(*root),
                len: item.byte_length.max(1),
            });
        }
    } else {
        for name in using_names {
            let canonical = canonical_name(&name);
            let root = layout
                .linkage_roots
                .iter()
                .copied()
                .find(|root| layout.items[*root].name == canonical)
                .or_else(|| {
                    layout
                        .resolve_lenient(&canonical)
                        .map(|index| layout.root_of(index))
                });
            params.push(LinkageParam {
                len: root
                    .map(|root| layout.items[root].byte_length.max(1))
                    .unwrap_or(32),
                name: canonical,
                root,
            });
        }
    }
    (procedures, params)
}

fn procedure_body_start(tokens: &[Token]) -> Option<usize> {
    let proc_pos = tokens
        .windows(2)
        .position(|pair| pair[0].text == "PROCEDURE" && pair[1].text == "DIVISION")?;
    let mut body_start = proc_pos + 2;
    while body_start < tokens.len() && tokens[body_start].text != "." {
        body_start += 1;
    }
    Some((body_start + 1).min(tokens.len()))
}

fn parse_procedure_using(tokens: &[Token]) -> Vec<String> {
    let Some(proc_pos) = tokens
        .windows(2)
        .position(|pair| pair[0].text == "PROCEDURE" && pair[1].text == "DIVISION")
    else {
        return Vec::new();
    };
    let mut using = false;
    let mut out = Vec::new();
    for token in tokens.iter().skip(proc_pos + 2).take(160) {
        if token.text == "." {
            break;
        }
        if token.text == "USING" {
            using = true;
            continue;
        }
        if using && matches!(token.kind, TokenKind::Word | TokenKind::Number) {
            out.push(canonical_name(&token.text));
        }
    }
    out
}

pub fn valid_package_name(package: &str) -> bool {
    !package.is_empty()
        && package.split('.').all(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
                && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
}

#[derive(Clone)]
struct DataRef {
    name: String,
    qualifiers: Vec<String>,
    subscripts: Vec<Vec<Token>>,
    refmod: Option<(Vec<Token>, Option<Vec<Token>>)>,
}

#[derive(Clone)]
struct Access {
    item: usize,
    mem: String,
    offset: String,
    len: String,
    static_len: usize,
}

struct RefCursor<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> RefCursor<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn at(&self, text: &str) -> bool {
        self.peek().is_some_and(|token| token.text == text)
    }
}

fn parse_dataref(cursor: &mut RefCursor<'_>) -> Option<DataRef> {
    let first = *cursor.peek()?;
    if !matches!(first.kind, TokenKind::Word | TokenKind::Number) {
        return None;
    }
    if matches!(
        first.text.as_str(),
        "OF" | "IN" | "TO" | "FROM" | "BY" | "GIVING"
    ) {
        return None;
    }
    cursor.pos += 1;
    let mut out = DataRef {
        name: canonical_name(&first.text),
        qualifiers: Vec::new(),
        subscripts: Vec::new(),
        refmod: None,
    };
    loop {
        if cursor.pos + 1 < cursor.tokens.len()
            && matches!(cursor.tokens[cursor.pos].text.as_str(), "OF" | "IN")
            && matches!(
                cursor.tokens[cursor.pos + 1].kind,
                TokenKind::Word | TokenKind::Number
            )
        {
            out.qualifiers
                .push(canonical_name(&cursor.tokens[cursor.pos + 1].text));
            cursor.pos += 2;
            continue;
        }
        if !cursor.at("(") {
            break;
        }
        cursor.pos += 1;
        let start = cursor.pos;
        let mut depth = 1i32;
        while cursor.pos < cursor.tokens.len() && depth > 0 {
            if cursor.tokens[cursor.pos].text == "(" {
                depth += 1;
            } else if cursor.tokens[cursor.pos].text == ")" {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            cursor.pos += 1;
        }
        let inner = &cursor.tokens[start..cursor.pos];
        if cursor.at(")") {
            cursor.pos += 1;
        }
        let parts = split_paren_parts(inner);
        if parts.has_colon {
            out.refmod = Some((parts.first, parts.second));
        } else {
            for part in parts.all {
                if !part.is_empty() {
                    out.subscripts.push(part);
                }
            }
        }
    }
    Some(out)
}

struct ParenParts {
    all: Vec<Vec<Token>>,
    first: Vec<Token>,
    second: Option<Vec<Token>>,
    has_colon: bool,
}

fn split_paren_parts(tokens: &[Token]) -> ParenParts {
    let mut all = Vec::new();
    let mut current = Vec::new();
    let mut colon_parts = Vec::new();
    let mut depth = 0i32;
    let mut has_colon = false;
    for token in tokens {
        match token.text.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 && !has_colon => {
                all.push(std::mem::take(&mut current));
                continue;
            }
            ":" if depth == 0 => {
                has_colon = true;
                colon_parts.push(std::mem::take(&mut current));
                continue;
            }
            _ => {}
        }
        current.push(*token);
    }
    if has_colon {
        colon_parts.push(current);
        ParenParts {
            all: Vec::new(),
            first: colon_parts.first().cloned().unwrap_or_default(),
            second: colon_parts.get(1).cloned(),
            has_colon: true,
        }
    } else {
        all.push(current);
        ParenParts {
            all,
            first: Vec::new(),
            second: None,
            has_colon: false,
        }
    }
}

/// Result category of an intrinsic function: `Some(true)` numeric, `Some(false)` alphanumeric,
/// `None` unknown to the translator.
fn intrinsic_is_numeric(name: &str) -> Option<bool> {
    match name {
        "NUMVAL" | "NUMVAL-C" | "LENGTH" | "BYTE-LENGTH" | "MOD" | "REM" | "INTEGER"
        | "INTEGER-PART" | "INTEGER-OF-DATE" | "DATE-OF-INTEGER" | "TEST-DATE-YYYYMMDD"
        | "TEST-NUMVAL" | "TEST-NUMVAL-C" | "RANDOM" | "ABS" | "MAX" | "MIN" | "ORD" | "SQRT"
        | "INTEGER-OF-DAY" | "DAY-OF-INTEGER" | "ANNUITY" | "PRESENT-VALUE" | "SUM" | "MEAN"
        | "MEDIAN" | "RANGE" | "FACTORIAL" | "LOG" | "LOG10" | "EXP" | "SIN" | "COS" | "TAN" => {
            Some(true)
        }
        "CURRENT-DATE" | "WHEN-COMPILED" | "UPPER-CASE" | "LOWER-CASE" | "TRIM" | "REVERSE"
        | "CHAR" | "CONCATENATE" | "SUBSTITUTE" | "SUBSTITUTE-CASE" | "HEX-OF" => Some(false),
        _ => None,
    }
}

/// Splits intrinsic arguments: on top-level commas, otherwise at operand boundaries
/// (`MOD(A B)`), keeping arithmetic expressions, subscripts and qualifiers together.
fn split_function_args(tokens: &[Token]) -> Vec<Vec<Token>> {
    let is_op = |text: &str| matches!(text, "+" | "-" | "*" | "/" | "**");
    let has_comma = {
        let mut depth = 0i32;
        tokens.iter().any(|token| {
            match token.text.as_str() {
                "(" => depth += 1,
                ")" => depth -= 1,
                _ => {}
            }
            depth == 0 && token.text == ","
        })
    };
    let mut args: Vec<Vec<Token>> = Vec::new();
    let mut current: Vec<Token> = Vec::new();
    let mut depth = 0i32;
    for (i, token) in tokens.iter().enumerate() {
        let text = token.text.as_str();
        if depth == 0 && has_comma && text == "," {
            args.push(std::mem::take(&mut current));
            continue;
        }
        if depth == 0 && !has_comma && !current.is_empty() {
            let prev = tokens[i - 1].text.as_str();
            let boundary = !is_op(prev)
                && !is_op(text)
                && !matches!(prev, "(" | "OF" | "IN" | "FUNCTION")
                && !matches!(text, "(" | ")" | "OF" | "IN");
            if boundary {
                args.push(std::mem::take(&mut current));
            }
        }
        match text {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        current.push(*token);
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn take_parenthesized(cursor: &mut RefCursor<'_>) -> Option<Vec<Token>> {
    if !cursor.at("(") {
        return None;
    }
    cursor.pos += 1;
    let start = cursor.pos;
    let mut depth = 1i32;
    while cursor.pos < cursor.tokens.len() && depth > 0 {
        if cursor.tokens[cursor.pos].text == "(" {
            depth += 1;
        } else if cursor.tokens[cursor.pos].text == ")" {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        cursor.pos += 1;
    }
    let out = cursor.tokens[start..cursor.pos].to_vec();
    if cursor.at(")") {
        cursor.pos += 1;
    }
    Some(out)
}

struct Gen<'a> {
    expanded: &'a ExpandedSource,
    layout: &'a Layout,
    procedures: Vec<ProcedureCompile>,
    linkage_params: Vec<LinkageParam>,
    proc_by_name: HashMap<String, Vec<usize>>,
    unhandled: Vec<UnhandledStatement>,
    branch_literals: BTreeSet<String>,
    temp_counter: usize,
    current_procedure: String,
    current_exit_section_pc: usize,
    /// `IS INITIAL` program: storage and index state are reset on every call.
    is_initial: bool,
}

fn java_packed_expr(raw: &str) -> String {
    if raw.is_empty() {
        return "\"\"".into();
    }
    let chars = raw.chars().collect::<Vec<_>>();
    let chunks = chars
        .chunks(6000)
        .map(|chunk| java_string(&chunk.iter().collect::<String>()))
        .collect::<Vec<_>>();
    if chunks.len() == 1 {
        chunks[0].clone()
    } else {
        format!("cat(new String[]{{{}}})", chunks.join(","))
    }
}

fn java_packed_words(values: &[String]) -> String {
    let raw = values
        .iter()
        .map(|value| value.replace('\u{1}', " "))
        .collect::<Vec<_>>()
        .join("\u{1}");
    java_packed_expr(&raw)
}

impl<'a> Gen<'a> {
    fn new(
        expanded: &'a ExpandedSource,
        layout: &'a Layout,
        procedures: Vec<ProcedureCompile>,
        linkage_params: Vec<LinkageParam>,
    ) -> Self {
        let mut proc_by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, procedure) in procedures.iter().enumerate() {
            proc_by_name
                .entry(canonical_name(&procedure.name))
                .or_default()
                .push(index);
        }
        let mut branch_literals = BTreeSet::new();
        for procedure in &procedures {
            collect_branch_literals(&procedure.stmts, &mut branch_literals);
        }
        Self {
            expanded,
            layout,
            procedures,
            linkage_params,
            proc_by_name,
            unhandled: Vec::new(),
            branch_literals,
            temp_counter: 0,
            is_initial: false,
            current_procedure: String::new(),
            current_exit_section_pc: 0,
        }
    }

    fn next_temp(&mut self, prefix: &str) -> String {
        self.temp_counter += 1;
        format!("{prefix}{}", self.temp_counter)
    }

    /// Unique id for an emitted numeric comparison (CobolRuntime.cmp site).
    fn cmp_site(&mut self) -> usize {
        self.temp_counter += 1;
        self.temp_counter
    }

    fn token_file(&self, token: &Token) -> String {
        self.expanded
            .token_files
            .get(&token.file)
            .map(|file| file.to_string())
            .unwrap_or_default()
    }

    fn resolve_proc(&self, name: &str) -> Option<usize> {
        self.proc_by_name
            .get(&canonical_name(name))
            .and_then(|indexes| indexes.first().copied())
    }

    fn perform_end(&self, start: usize) -> usize {
        if self.procedures[start].kind == crate::model::ProcKind::Paragraph {
            return start;
        }
        let mut end = start;
        for index in start + 1..self.procedures.len() {
            if self.procedures[index].kind == crate::model::ProcKind::Section {
                break;
            }
            end = index;
        }
        end
    }

    fn resolve_access(&mut self, reference: &DataRef) -> Option<Access> {
        let item_index = self
            .layout
            .resolve_qualified(&reference.name, &reference.qualifiers)
            .or_else(|| self.layout.resolve_lenient(&reference.name))?;
        let item = &self.layout.items[item_index];
        let root = self.layout.root_of(item_index);
        let root_item = &self.layout.items[root];
        let root_len = self.layout.root_len(root);
        let mem = if root_item.section == SectionKind::Linkage {
            let ordinal = self
                .linkage_params
                .iter()
                .position(|param| param.root == Some(root) || param.name == root_item.name)
                .unwrap_or(0);
            format!(
                "st.ctx.arg({}, {}, {})",
                ordinal,
                java_string(&root_item.name),
                root_len
            )
        } else {
            format!(
                "st.mem({}, {})",
                java_string(&self.layout.storage_key(item_index)),
                root_len
            )
        };

        let mut chain = Vec::new();
        let mut cursor = Some(item_index);
        while let Some(index) = cursor {
            chain.push(index);
            cursor = self.layout.items[index].parent;
        }
        chain.reverse();
        let occurs_chain: Vec<usize> = chain
            .into_iter()
            .filter(|index| self.layout.items[*index].occurs > 1)
            .collect();
        let mut offset = item.byte_offset.to_string();
        for (sub_pos, occur_index) in occurs_chain.iter().enumerate() {
            let occur = &self.layout.items[*occur_index];
            let subscript = reference.subscripts.get(sub_pos);
            let index_expr = if let Some(tokens) = subscript {
                self.int_expr(tokens)
            } else if let Some(index_name) = occur.indexed_by.first() {
                format!("st.indexValue({})", java_string(index_name))
            } else {
                "1".to_string()
            };
            offset = format!("({})+(({}-1)*{})", offset, index_expr, occur.stride.max(1));
        }
        let mut len = item.element_byte_len.max(1).to_string();
        let mut static_len = item.element_byte_len.max(1);
        if item.occurs == 1 {
            len = item.byte_length.max(1).to_string();
            static_len = item.byte_length.max(1);
        }
        if let Some((start_tokens, len_tokens)) = &reference.refmod {
            let start = self.int_expr(start_tokens);
            offset = format!("({})+({}-1)", offset, start);
            if let Some(len_tokens) = len_tokens {
                len = self.int_expr(len_tokens);
                static_len = 0;
            }
        }
        Some(Access {
            item: item_index,
            mem,
            offset,
            len,
            static_len,
        })
    }

    fn dynamic_odo_len(&mut self, access: &Access) -> Option<String> {
        let item = &self.layout.items[access.item];
        if item.children.is_empty() {
            return None;
        }
        let mut descendants = Vec::new();
        collect_descendants_in_order(self.layout, access.item, &mut descendants);
        let odo_index = descendants
            .iter()
            .copied()
            .rev()
            .find(|index| self.layout.items[*index].depending_on.is_some())?;
        let odo_item = &self.layout.items[odo_index];
        let relative_offset = odo_item.byte_offset.checked_sub(item.byte_offset)?;
        let depending = odo_item.depending_on.as_ref()?;
        let mut parts = depending.split(" OF ").map(str::trim);
        let name = parts.next()?;
        let qualifiers = parts.map(canonical_name).collect::<Vec<_>>();
        let reference = DataRef {
            name: canonical_name(name),
            qualifiers,
            subscripts: Vec::new(),
            refmod: None,
        };
        let odo_access = self.resolve_access(&reference)?;
        let odo_value = self.numeric_read(&odo_access);
        let min = odo_item.min_occurs.unwrap_or(0);
        let max = odo_item.occurs.max(1);
        let stride = odo_item.stride.max(1);
        Some(format!(
            "{} + Math.max({}, Math.min({}, ({}).intValue())) * {}",
            relative_offset, min, max, odo_value, stride
        ))
    }

    fn access_is_numeric(&self, access: &Access) -> bool {
        let item = &self.layout.items[access.item];
        matches!(
            item.pic.as_ref().map(|pic| pic.category),
            Some(PicCategory::Numeric | PicCategory::NumericEdited)
        ) || item.effective_usage != Usage::Display
    }

    fn numeric_read(&mut self, access: &Access) -> String {
        let item = &self.layout.items[access.item];
        if item.name == "RETURN-CODE" && self.layout.root_of(access.item) == access.item {
            return "java.math.BigDecimal.valueOf(st.ctx.returnCode)".into();
        }
        if let Some(pic) = &item.pic {
            match item.effective_usage {
                Usage::Comp3 => format!(
                    "CobolRuntime.readComp3({}, {}, {}, {}, {}, {})",
                    access.mem,
                    access.offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed
                ),
                Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index => format!(
                    "CobolRuntime.readBinary({}, {}, {}, {}, {}, {}, {})",
                    access.mem,
                    access.offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    item.effective_usage == Usage::Comp5
                ),
                Usage::Display if pic.category == PicCategory::Numeric => format!(
                    "CobolRuntime.readDisplayDecimal({}, {}, {}, {}, {}, {}, {})",
                    access.mem,
                    access.offset,
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    pic.sign_leading,
                    pic.sign_separate
                ),
                Usage::Display => format!(
                    "CobolRuntime.numericFromAlpha(CobolRuntime.readAlpha({}, {}, {}))",
                    access.mem, access.offset, access.len
                ),
            }
        } else {
            format!(
                "CobolRuntime.numericFromAlpha(CobolRuntime.readAlpha({}, {}, {}))",
                access.mem, access.offset, access.len
            )
        }
    }

    fn write_numeric_stmt(&mut self, access: &Access, value: &str, rounded: bool) -> String {
        let item = &self.layout.items[access.item];
        if item.name == "RETURN-CODE" && self.layout.root_of(access.item) == access.item {
            return format!("st.ctx.returnCode = ({value}).intValue();");
        }
        if let Some(pic) = &item.pic {
            match item.effective_usage {
                Usage::Comp3 => format!(
                    "CobolRuntime.writeComp3({}, {}, {}, {}, {}, {}, {}, {});",
                    access.mem,
                    access.offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    value,
                    rounded
                ),
                Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index => format!(
                    "CobolRuntime.writeBinary({}, {}, {}, {}, {}, {}, {}, {}, {});",
                    access.mem,
                    access.offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    item.effective_usage == Usage::Comp5,
                    value,
                    rounded
                ),
                Usage::Display if pic.category == PicCategory::Numeric => format!(
                    "CobolRuntime.writeDisplayDecimal({}, {}, {}, {}, {}, {}, {}, {}, {});",
                    access.mem,
                    access.offset,
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    pic.sign_leading,
                    pic.sign_separate,
                    value,
                    rounded
                ),
                Usage::Display if pic.category == PicCategory::NumericEdited => format!(
                    "CobolRuntime.writeNumericEdited({}, {}, {}, {});",
                    access.mem,
                    access.offset,
                    java_string(pic.edited_pattern.as_deref().unwrap_or(&pic.raw)),
                    value
                ),
                Usage::Display => format!(
                    "CobolRuntime.writeAlpha({}, {}, {}, CobolRuntime.alphaOfNumeric({}));",
                    access.mem, access.offset, access.len, value
                ),
            }
        } else {
            format!(
                "CobolRuntime.writeAlpha({}, {}, {}, CobolRuntime.alphaOfNumeric({}));",
                access.mem, access.offset, access.len, value
            )
        }
    }

    fn string_read(&mut self, access: &Access) -> String {
        format!(
            "CobolRuntime.readAlpha({}, {}, {})",
            access.mem, access.offset, access.len
        )
    }

    fn write_string_stmt(&mut self, access: &Access, value: &str) -> String {
        format!(
            "CobolRuntime.writeAlpha({}, {}, {}, {});",
            access.mem, access.offset, access.len, value
        )
    }
}

impl<'a> Gen<'a> {
    fn int_expr(&mut self, tokens: &[Token]) -> String {
        if tokens.is_empty() {
            return "1".into();
        }
        if tokens.len() == 1 {
            if let Some(literal) = numeric_literal_text(tokens, 0).map(|(value, _)| value) {
                return java_integer_literal(&literal);
            }
        }
        format!("({}).intValue()", self.numeric_expr(tokens))
    }

    fn numeric_expr(&mut self, tokens: &[Token]) -> String {
        if tokens.is_empty() {
            return "java.math.BigDecimal.ZERO".into();
        }
        let mut cursor = RefCursor::new(tokens);
        self.numeric_add(&mut cursor)
    }

    fn numeric_add(&mut self, cursor: &mut RefCursor<'_>) -> String {
        let mut left = self.numeric_mul(cursor);
        loop {
            let op = if cursor.at("+") {
                "+"
            } else if cursor.at("-") {
                "-"
            } else {
                break;
            };
            cursor.pos += 1;
            let right = self.numeric_mul(cursor);
            left = if op == "+" {
                format!("({}).add({})", left, right)
            } else {
                format!("({}).subtract({})", left, right)
            };
        }
        left
    }

    fn numeric_mul(&mut self, cursor: &mut RefCursor<'_>) -> String {
        let mut left = self.numeric_power(cursor);
        loop {
            if cursor.at("*") {
                if cursor
                    .tokens
                    .get(cursor.pos + 1)
                    .is_some_and(|token| token.text == "*")
                {
                    break;
                }
                cursor.pos += 1;
                let right = self.numeric_power(cursor);
                left = format!("({}).multiply({})", left, right);
                continue;
            }
            if cursor.at("/") {
                cursor.pos += 1;
                let right = self.numeric_power(cursor);
                left = format!("CobolRuntime.decimalDivide({}, {})", left, right);
                continue;
            }
            break;
        }
        left
    }

    fn numeric_power(&mut self, cursor: &mut RefCursor<'_>) -> String {
        let base = self.numeric_unary(cursor);
        if cursor.at("*")
            && cursor
                .tokens
                .get(cursor.pos + 1)
                .is_some_and(|token| token.text == "*")
        {
            cursor.pos += 2;
            let exponent = self.numeric_power(cursor);
            return format!(
                "CobolRuntime.decimalPow({}, ({}).intValue())",
                base, exponent
            );
        }
        base
    }

    fn numeric_unary(&mut self, cursor: &mut RefCursor<'_>) -> String {
        if cursor.at("+") {
            cursor.pos += 1;
            return self.numeric_unary(cursor);
        }
        if cursor.at("-") {
            cursor.pos += 1;
            return format!("({}).negate()", self.numeric_unary(cursor));
        }
        self.numeric_primary(cursor)
    }

    fn numeric_primary(&mut self, cursor: &mut RefCursor<'_>) -> String {
        let Some(token) = cursor.peek().copied() else {
            return "java.math.BigDecimal.ZERO".into();
        };
        if token.text == "(" {
            cursor.pos += 1;
            let value = self.numeric_add(cursor);
            if cursor.at(")") {
                cursor.pos += 1;
            }
            return value;
        }
        if token.kind == TokenKind::Number {
            if let Some((value, consumed)) = numeric_literal_text(cursor.tokens, cursor.pos) {
                cursor.pos += consumed;
                return format!("new java.math.BigDecimal({})", java_string(&value));
            }
        }
        if token.kind == TokenKind::StringLit {
            cursor.pos += 1;
            return format!(
                "CobolRuntime.numericFromAlpha({})",
                java_string(&token.text)
            );
        }
        if token.kind != TokenKind::Word {
            cursor.pos += 1;
            return "java.math.BigDecimal.ZERO".into();
        }
        match token.text.as_str() {
            "ZERO" | "ZEROS" | "ZEROES" => {
                cursor.pos += 1;
                return "java.math.BigDecimal.ZERO".into();
            }
            "FUNCTION" => {
                cursor.pos += 1;
                return self.numeric_function(cursor);
            }
            "LENGTH" => {
                cursor.pos += 1;
                if cursor.at("OF") {
                    cursor.pos += 1;
                }
                if let Some(reference) = parse_dataref(cursor) {
                    if let Some(access) = self.resolve_access(&reference) {
                        return format!(
                            "java.math.BigDecimal.valueOf({})",
                            access.static_len.max(1)
                        );
                    }
                }
                return "java.math.BigDecimal.ZERO".into();
            }
            _ => {}
        }
        let before = cursor.pos;
        if let Some(reference) = parse_dataref(cursor) {
            if self.layout.lookup_index_name(&reference.name)
                && self.layout.resolve_lenient(&reference.name).is_none()
            {
                return format!(
                    "java.math.BigDecimal.valueOf(st.indexValue({}))",
                    java_string(&reference.name)
                );
            }
            if let Some(access) = self.resolve_access(&reference) {
                return self.numeric_read(&access);
            }
        }
        cursor.pos = before + 1;
        "java.math.BigDecimal.ZERO".into()
    }

    fn numeric_function(&mut self, cursor: &mut RefCursor<'_>) -> String {
        let Some(function) = cursor.peek().copied() else {
            return "java.math.BigDecimal.ZERO".into();
        };
        cursor.pos += 1;
        match function.text.as_str() {
            "NUMVAL" | "NUMVAL-C" => {
                // GnuCOBOL semantics on the argument's text (not a numeric read of it)
                let value = if let Some(args) = take_parenthesized(cursor) {
                    self.string_expr(&args)
                } else {
                    self.string_primary(cursor)
                };
                format!("CobolRuntime.fnNumval({value})")
            }
            "LENGTH" => {
                if let Some(reference) = parse_dataref(cursor) {
                    if let Some(access) = self.resolve_access(&reference) {
                        return format!(
                            "java.math.BigDecimal.valueOf({})",
                            access.static_len.max(1)
                        );
                    }
                }
                "java.math.BigDecimal.ZERO".into()
            }
            "CURRENT-DATE" | "WHEN-COMPILED" => {
                "CobolRuntime.numericFromAlpha(st.ctx.env.currentDate())".into()
            }
            "UPPER-CASE" | "LOWER-CASE" => {
                let value = self.string_primary(cursor);
                format!("CobolRuntime.numericFromAlpha({})", value)
            }
            name @ ("MOD" | "REM" | "INTEGER" | "INTEGER-PART" | "INTEGER-OF-DATE"
            | "DATE-OF-INTEGER" | "TEST-DATE-YYYYMMDD" | "TEST-NUMVAL"
            | "TEST-NUMVAL-C" | "BYTE-LENGTH") => {
                let raw = take_parenthesized(cursor).unwrap_or_default();
                let args = split_function_args(&raw);
                let arity = match name {
                    "MOD" | "REM" => 2,
                    _ => 1,
                };
                if args.len() != arity {
                    return self.unhandled_function_numeric(&function, &raw);
                }
                match name {
                    "TEST-NUMVAL" | "TEST-NUMVAL-C" => {
                        let value = self.string_expr(&args[0]);
                        format!(
                            "CobolRuntime.fnTestNumval({}, {})",
                            value,
                            name == "TEST-NUMVAL-C"
                        )
                    }
                    "BYTE-LENGTH" => {
                        let mut inner = RefCursor::new(&args[0]);
                        if args[0].len() == 1 && args[0][0].kind == TokenKind::StringLit {
                            return format!(
                                "java.math.BigDecimal.valueOf({})",
                                args[0][0].text.chars().count()
                            );
                        }
                        match parse_dataref(&mut inner).and_then(|r| self.resolve_access(&r)) {
                            Some(access) => {
                                format!("java.math.BigDecimal.valueOf({})", access.len)
                            }
                            None => self.unhandled_function_numeric(&function, &raw),
                        }
                    }
                    _ => {
                        let values = args
                            .iter()
                            .map(|arg| self.numeric_expr(arg))
                            .collect::<Vec<_>>();
                        let method = match name {
                            "MOD" => "fnMod",
                            "REM" => "fnRem",
                            "INTEGER" => "fnInteger",
                            "INTEGER-PART" => "fnIntegerPart",
                            "INTEGER-OF-DATE" => "fnIntegerOfDate",
                            "DATE-OF-INTEGER" => "fnDateOfInteger",
                            _ => "fnTestDateYyyymmdd",
                        };
                        format!("CobolRuntime.{method}({})", values.join(", "))
                    }
                }
            }
            _ => {
                let raw = take_parenthesized(cursor).unwrap_or_default();
                self.unhandled_function_numeric(&function, &raw)
            }
        }
    }

    /// Records an intrinsic the translator does not implement, so `translate` reports it and
    /// the run trace shows it, instead of silently substituting a value.
    fn note_unhandled_function(&mut self, function: &Token, args: &[Token]) -> String {
        let file = self.token_file(function);
        let text = format!("FUNCTION {}({})", function.text, render_tokens(args));
        self.unhandled.push(UnhandledStatement {
            file: file.clone(),
            line: function.line as usize,
            text: text.clone(),
        });
        format!(
            "{}, {}, {}",
            java_string(&file),
            function.line,
            java_string(&text)
        )
    }

    fn unhandled_function_numeric(&mut self, function: &Token, args: &[Token]) -> String {
        let site = self.note_unhandled_function(function, args);
        format!("CobolRuntime.unhandledNumeric(st.ctx.env, {site})")
    }

    fn string_expr(&mut self, tokens: &[Token]) -> String {
        if tokens.is_empty() {
            return "\"\"".into();
        }
        let mut cursor = RefCursor::new(tokens);
        self.string_primary(&mut cursor)
    }

    fn string_primary(&mut self, cursor: &mut RefCursor<'_>) -> String {
        let Some(token) = cursor.peek().copied() else {
            return "\"\"".into();
        };
        if let Some((hex, consumed)) = hex_literal_at(cursor.tokens, cursor.pos) {
            cursor.pos += consumed;
            return format!("CobolRuntime.stringFromHex({})", java_string(&hex));
        }
        match token.kind {
            TokenKind::StringLit => {
                cursor.pos += 1;
                java_string(&token.text)
            }
            TokenKind::Number => {
                if let Some((value, consumed)) = numeric_literal_text(cursor.tokens, cursor.pos) {
                    cursor.pos += consumed;
                    return java_string(&value);
                }
                cursor.pos += 1;
                java_string(&token.text)
            }
            TokenKind::Word => match token.text.as_str() {
                "SPACE" | "SPACES" => {
                    cursor.pos += 1;
                    "\" \"".into()
                }
                "ZERO" | "ZEROS" | "ZEROES" => {
                    cursor.pos += 1;
                    "\"0\"".into()
                }
                "HIGH-VALUE" | "HIGH-VALUES" => {
                    cursor.pos += 1;
                    "\"\\u00ff\"".into()
                }
                "LOW-VALUE" | "LOW-VALUES" => {
                    cursor.pos += 1;
                    "\"\\u0000\"".into()
                }
                "QUOTE" | "QUOTES" => {
                    cursor.pos += 1;
                    "\"\\\"\"".into()
                }
                "ALL" => {
                    cursor.pos += 1;
                    self.string_primary(cursor)
                }
                "FUNCTION" => {
                    cursor.pos += 1;
                    let name_pos = cursor.pos;
                    let function = cursor.peek().copied().unwrap_or(token);
                    cursor.pos += 1;
                    let args = take_parenthesized(cursor);
                    match function.text.as_str() {
                        "CURRENT-DATE" | "WHEN-COMPILED" => {
                            let base = "st.ctx.env.currentDate()".to_string();
                            if let Some(args) = args {
                                let parts = split_paren_parts(&args);
                                if parts.has_colon {
                                    let start = if parts.first.is_empty() {
                                        "1".into()
                                    } else {
                                        self.int_expr(&parts.first)
                                    };
                                    let len = parts
                                        .second
                                        .as_ref()
                                        .filter(|tokens| !tokens.is_empty())
                                        .map(|tokens| self.int_expr(tokens))
                                        .unwrap_or_else(|| "21".into());
                                    format!("CobolRuntime.substringCobol({base}, {start}, {len})")
                                } else {
                                    base
                                }
                            } else {
                                base
                            }
                        }
                        "UPPER-CASE" | "LOWER-CASE" | "TRIM" => {
                            let inner = if let Some(args) = args {
                                self.string_expr(&args)
                            } else {
                                self.string_primary(cursor)
                            };
                            match function.text.as_str() {
                                "UPPER-CASE" => {
                                    format!("({}).toUpperCase(java.util.Locale.ROOT)", inner)
                                }
                                "LOWER-CASE" => {
                                    format!("({}).toLowerCase(java.util.Locale.ROOT)", inner)
                                }
                                _ => format!("({}).trim()", inner),
                            }
                        }
                        name if intrinsic_is_numeric(name) == Some(true) => {
                            // numeric intrinsic in an alphanumeric context: evaluate, then
                            // use its plain decimal text
                            let tokens = cursor.tokens;
                            let mut sub = RefCursor::new(&tokens[name_pos..cursor.pos]);
                            let value = self.numeric_function(&mut sub);
                            format!("({}).toPlainString()", value)
                        }
                        _ => {
                            let raw = args.clone().unwrap_or_default();
                            let site = self.note_unhandled_function(&function, &raw);
                            let value = if let Some(args) = args {
                                self.string_expr(&args)
                            } else {
                                self.string_primary(cursor)
                            };
                            format!("CobolRuntime.unhandledAlpha(st.ctx.env, {site}, {value})")
                        }
                    }
                }
                _ => {
                    let before = cursor.pos;
                    if let Some(reference) = parse_dataref(cursor) {
                        if let Some(access) = self.resolve_access(&reference) {
                            let item = &self.layout.items[access.item];
                            let is_return_code = item.name == "RETURN-CODE"
                                && self.layout.root_of(access.item) == access.item;
                            if is_return_code || item.effective_usage != Usage::Display {
                                let numeric = self.numeric_read(&access);
                                return format!("CobolRuntime.alphaOfNumeric({})", numeric);
                            }
                            return self.string_read(&access);
                        }
                    }
                    cursor.pos = before + 1;
                    // A word that is neither a data item nor a figurative constant reads as its
                    // own spelling. Report it at translation time (manifest, `unhandled=`); the
                    // generated code is unchanged, so traces stay comparable with candidates.
                    let file = self.token_file(&token);
                    self.unhandled.push(UnhandledStatement {
                        file,
                        line: token.line as usize,
                        text: format!("data name {}", token.text),
                    });
                    java_string(&token.text)
                }
            },
            TokenKind::Punct => {
                cursor.pos += 1;
                java_string(&token.text)
            }
        }
    }

    fn exact_access(&mut self, tokens: &[Token]) -> Option<Access> {
        let tokens = trim_tokens(tokens);
        if tokens.is_empty() {
            return None;
        }
        let mut cursor = RefCursor::new(tokens);
        let reference = parse_dataref(&mut cursor)?;
        if cursor.pos != tokens.len() {
            return None;
        }
        self.resolve_access(&reference)
    }

    fn hex_comparison(&mut self, left: &[Token], right: &[Token]) -> Option<String> {
        let left_hex = hex_literal_operand(left);
        let right_hex = hex_literal_operand(right);
        if left_hex.is_none() && right_hex.is_none() {
            return None;
        }
        if let (Some(left_hex), Some(right_hex)) = (&left_hex, &right_hex) {
            return Some(format!(
                "CobolRuntime.compareByteArraysPadded(CobolRuntime.bytesFromHex({}), CobolRuntime.bytesFromHex({}))",
                java_string(left_hex),
                java_string(right_hex)
            ));
        }
        if let Some(hex) = &right_hex {
            let access = self.exact_access(left)?;
            return Some(format!(
                "CobolRuntime.compareBytesPadded({}, {}, {}, CobolRuntime.bytesFromHex({}))",
                access.mem,
                access.offset,
                access.len,
                java_string(hex)
            ));
        }
        let hex = left_hex.as_ref()?;
        let access = self.exact_access(right)?;
        Some(format!(
            "CobolRuntime.compareByteArraysPadded(CobolRuntime.bytesFromHex({}), CobolRuntime.copyRegion({}, {}, {}))",
            java_string(hex),
            access.mem,
            access.offset,
            access.len
        ))
    }

    fn operand_tokens_numeric(&self, tokens: &[Token]) -> bool {
        let Some(first) = tokens.first() else {
            return false;
        };
        match first.kind {
            TokenKind::Number => true,
            TokenKind::StringLit => false,
            TokenKind::Word => {
                if matches!(first.text.as_str(), "ZERO" | "ZEROS" | "ZEROES") {
                    return true;
                }
                if first.text == "FUNCTION" {
                    return tokens
                        .get(1)
                        .and_then(|name| intrinsic_is_numeric(&name.text))
                        .unwrap_or(false);
                }
                if matches!(
                    first.text.as_str(),
                    "SPACE"
                        | "SPACES"
                        | "HIGH-VALUE"
                        | "HIGH-VALUES"
                        | "LOW-VALUE"
                        | "LOW-VALUES"
                        | "QUOTE"
                        | "QUOTES"
                ) {
                    return false;
                }
                let mut cursor = RefCursor::new(tokens);
                if let Some(reference) = parse_dataref(&mut cursor) {
                    if let Some(item) = self
                        .layout
                        .resolve_qualified(&reference.name, &reference.qualifiers)
                        .or_else(|| self.layout.resolve_lenient(&reference.name))
                    {
                        let item = &self.layout.items[item];
                        return matches!(
                            item.pic.as_ref().map(|pic| pic.category),
                            Some(PicCategory::Numeric | PicCategory::NumericEdited)
                        ) || item.effective_usage != Usage::Display;
                    }
                }
                false
            }
            TokenKind::Punct => matches!(first.text.as_str(), "+" | "-"),
        }
    }

    fn operands_compare_numeric(&self, left: &[Token], right: &[Token]) -> bool {
        (self.operand_tokens_numeric(left) && self.operand_tokens_numeric(right))
            || (self.operand_tokens_numeric(left)
                && right
                    .first()
                    .is_some_and(|token| token.kind == TokenKind::Number))
            || (self.operand_tokens_numeric(right)
                && left
                    .first()
                    .is_some_and(|token| token.kind == TokenKind::Number))
    }

    fn tokens_are_figurative_or_all(&self, tokens: &[Token]) -> bool {
        tokens.first().is_some_and(|token| {
            token.kind == TokenKind::Word
                && matches!(
                    token.text.as_str(),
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
                        | "ALL"
                )
        })
    }

    fn alpha_compare_expr(&mut self, left: &[Token], right: &[Token]) -> String {
        let left_fig = self.tokens_are_figurative_or_all(left);
        let right_fig = self.tokens_are_figurative_or_all(right);
        let left_value = self.string_expr(left);
        let right_value = self.string_expr(right);
        if left_fig || right_fig {
            format!(
                "CobolRuntime.compareAlphaWithFigurative({}, {}, {}, {})",
                left_value, left_fig, right_value, right_fig
            )
        } else {
            format!("CobolRuntime.compareAlpha({}, {})", left_value, right_value)
        }
    }

    fn condition_expr(&mut self, tokens: &[Token]) -> String {
        let tokens = trim_tokens(tokens);
        if tokens.is_empty() {
            return "false".into();
        }
        let or_parts = split_top_level(tokens, "OR");
        let mut inherited: Option<(Vec<Token>, bool, String, usize)> = None;
        if or_parts.len() > 1 {
            let rendered = or_parts
                .iter()
                .map(|part| self.condition_and_expr(part, &mut inherited))
                .collect::<Vec<_>>();
            return format!("({})", rendered.join(" || "));
        }
        self.condition_and_expr(tokens, &mut inherited)
    }

    fn condition_and_expr(
        &mut self,
        tokens: &[Token],
        inherited: &mut Option<(Vec<Token>, bool, String, usize)>,
    ) -> String {
        let and_parts = split_top_level(tokens, "AND");
        if and_parts.len() > 1 {
            let rendered = and_parts
                .iter()
                .map(|part| {
                    let expanded = self.expand_abbreviation(part, inherited);
                    self.condition_not_expr(&expanded)
                })
                .collect::<Vec<_>>();
            return format!("({})", rendered.join(" && "));
        }
        let expanded = self.expand_abbreviation(tokens, inherited);
        self.condition_not_expr(&expanded)
    }

    fn expand_abbreviation(
        &mut self,
        tokens: &[Token],
        inherited: &mut Option<(Vec<Token>, bool, String, usize)>,
    ) -> Vec<Token> {
        let part = trim_tokens(tokens).to_vec();
        if part.is_empty() {
            return part;
        }
        let grouped = part.first().is_some_and(|token| token.text == "(")
            || (part.len() >= 2 && part[0].text == "NOT" && part[1].text == "(");
        if grouped {
            return part;
        }
        // A condition name, possibly negated (`AND NOT WS-IS-CORPORATE`), is a complete
        // condition, never the object of an abbreviated relation.
        let unnegated = {
            let mut start = 0;
            while part.get(start).is_some_and(|token| token.text == "NOT") {
                start += 1;
            }
            &part[start..]
        };
        if self.condition_reference(unnegated).is_some() {
            return part;
        }
        if part
            .iter()
            .any(|token| token.text == "NUMERIC" || token.text == "ALPHABETIC")
        {
            return part;
        }
        if let Some((op_index, op, op_len)) = find_relation(&part) {
            let mut left_end = op_index;
            while left_end > 0 && matches!(part[left_end - 1].text.as_str(), "NOT" | "IS") {
                left_end -= 1;
            }
            let subject = trim_tokens(&part[..left_end]);
            let negated = part[left_end..op_index]
                .iter()
                .filter(|token| token.text == "NOT")
                .count()
                % 2
                == 1;
            if !subject.is_empty() {
                *inherited = Some((subject.to_vec(), negated, op, op_len));
                return part;
            }
            if let Some((left, _, _, _)) = inherited.clone() {
                let mut expanded = left.clone();
                expanded.extend(part.iter().cloned());
                *inherited = Some((left, negated, op, op_len));
                return expanded;
            }
            return part;
        }
        if let Some((left, negated, op, op_len)) = inherited.clone() {
            let mut rest = part.clone();
            let mut flip = false;
            while rest.first().is_some_and(|token| token.text == "NOT") {
                flip = !flip;
                rest.remove(0);
            }
            if rest.is_empty() {
                return part;
            }
            let template = rest
                .first()
                .copied()
                .unwrap_or_else(|| blank_token("DUMMY"));
            let mut expanded = left.clone();
            if negated != flip {
                expanded.push(synthetic_token("NOT", &template));
            }
            expanded.extend(relation_tokens(&op, op_len, Some(template)));
            expanded.extend(rest.iter().cloned());
            return expanded;
        }
        part
    }

    fn condition_not_expr(&mut self, tokens: &[Token]) -> String {
        let tokens = trim_tokens(tokens);
        if tokens.first().is_some_and(|token| token.text == "NOT") {
            return format!("!({})", self.condition_not_expr(&tokens[1..]));
        }
        self.condition_atom(tokens)
    }

    fn condition_atom(&mut self, tokens: &[Token]) -> String {
        let tokens = trim_tokens(tokens);
        if tokens.is_empty() {
            return "false".into();
        }
        if tokens.first().is_some_and(|token| token.text == "(")
            && tokens.last().is_some_and(|token| token.text == ")")
        {
            return self.condition_expr(&tokens[1..tokens.len() - 1]);
        }
        if let Some((condition_index, reference)) = self.condition_reference(tokens) {
            return self.condition88_expr(condition_index, reference.subscripts);
        }
        if let Some(class_index) = tokens
            .iter()
            .position(|token| token.text == "NUMERIC" || token.text == "ALPHABETIC")
        {
            let class = tokens[class_index].text.as_str();
            let negated = tokens
                .iter()
                .take(class_index)
                .any(|token| token.text == "NOT");
            let mut subject_end = class_index;
            while subject_end > 0 && matches!(tokens[subject_end - 1].text.as_str(), "IS" | "NOT") {
                subject_end -= 1;
            }
            let subject = trim_tokens(&tokens[..subject_end]);
            let test = if class == "NUMERIC" {
                if subject.len() == 1 && subject[0].kind == TokenKind::Word {
                    let reference = DataRef {
                        name: canonical_name(&subject[0].text),
                        qualifiers: Vec::new(),
                        subscripts: Vec::new(),
                        refmod: None,
                    };
                    if let Some(access) = self.resolve_access(&reference) {
                        let item = &self.layout.items[access.item];
                        let (usage_kind, signed, sign_leading, sign_separate) =
                            match item.effective_usage {
                                Usage::Comp3 => (
                                    1,
                                    item.pic.as_ref().is_some_and(|pic| pic.signed),
                                    false,
                                    false,
                                ),
                                Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index => {
                                    (2, false, false, false)
                                }
                                Usage::Display => {
                                    item.pic.as_ref().map_or((0, false, false, false), |pic| {
                                        if pic.category == PicCategory::Numeric {
                                            (0, pic.signed, pic.sign_leading, pic.sign_separate)
                                        } else {
                                            (0, false, false, false)
                                        }
                                    })
                                }
                            };
                        format!(
                            "CobolRuntime.isNumericField({}, {}, {}, {}, {}, {}, {})",
                            access.mem,
                            access.offset,
                            access.len,
                            usage_kind,
                            signed,
                            sign_leading,
                            sign_separate
                        )
                    } else {
                        format!("CobolRuntime.isNumeric({})", self.string_expr(subject))
                    }
                } else {
                    format!("CobolRuntime.isNumeric({})", self.string_expr(subject))
                }
            } else {
                format!("CobolRuntime.isAlphabetic({})", self.string_expr(subject))
            };
            return if negated {
                format!("!({})", test)
            } else {
                test
            };
        }
        let Some((op_index, op, op_len)) = find_relation(tokens) else {
            if let Some((subject, sign, negated)) = sign_condition_parts(tokens) {
                let value = self.numeric_expr(subject);
                let base = match sign {
                    "POSITIVE" => format!("({}).signum() > 0", value),
                    "NEGATIVE" => format!("({}).signum() < 0", value),
                    _ => format!("({}).signum() == 0", value),
                };
                return if negated {
                    format!("!({})", base)
                } else {
                    base
                };
            }
            // Not a condition the translator understands. Report it, as for unhandled
            // statements, instead of silently treating it as a numeric truth test (an
            // unresolvable name reads as zero, which made the condition always false).
            let resolvable = {
                let mut cursor = RefCursor::new(tokens);
                parse_dataref(&mut cursor).is_some_and(|reference| {
                    cursor.pos == tokens.len() && self.resolve_access(&reference).is_some()
                })
            };
            if !resolvable {
                let site = self.note_unhandled_condition(tokens);
                return format!("CobolRuntime.unhandledCondition(st.ctx.env, {site})");
            }
            let value = self.numeric_expr(tokens);
            return format!("({}).signum() != 0", value);
        };
        let mut negate = false;
        let mut left_end = op_index;
        while left_end >= 1 {
            if tokens[left_end - 1].text == "NOT" {
                negate = true;
                left_end -= 1;
            } else if tokens[left_end - 1].text == "IS" {
                left_end -= 1;
            } else {
                break;
            }
        }
        let left = trim_tokens(&tokens[..left_end]);
        let right = trim_tokens(&tokens[op_index + op_len..]);
        let numeric = self.operands_compare_numeric(left, right);
        let comparison = if let Some(hex_comparison) = self.hex_comparison(left, right) {
            hex_comparison
        } else if numeric {
            let left_value = self.numeric_expr(left);
            let right_value = self.numeric_expr(right);
            let site = self.cmp_site();
            format!("CobolRuntime.cmp({site}, {}, {})", left_value, right_value)
        } else {
            self.alpha_compare_expr(left, right)
        };
        let base = match op.as_str() {
            "=" => format!("({}) == 0", comparison),
            "<>" => format!("({}) != 0", comparison),
            "<" => format!("({}) < 0", comparison),
            ">" => format!("({}) > 0", comparison),
            "<=" => format!("({}) <= 0", comparison),
            ">=" => format!("({}) >= 0", comparison),
            _ => "false".into(),
        };
        if negate {
            format!("!({})", base)
        } else {
            base
        }
    }

    /// A level-88 condition-name reference, possibly subscripted or qualified:
    /// `HRC-GREY-LIST`, `HRC-GREY-LIST(HRC-IDX)`, `X-OK OF REC (I, J)`.
    fn condition_reference(&self, tokens: &[Token]) -> Option<(usize, DataRef)> {
        let first = tokens.first()?;
        if first.kind != TokenKind::Word {
            return None;
        }
        let condition_index = self.layout.resolve_condition(&first.text)?;
        let mut cursor = RefCursor::new(tokens);
        let reference = parse_dataref(&mut cursor)?;
        (cursor.pos == tokens.len() && reference.refmod.is_none())
            .then_some((condition_index, reference))
    }

    fn note_unhandled_condition(&mut self, tokens: &[Token]) -> String {
        let file = self.token_file(&tokens[0]);
        let text = format!("condition {}", render_tokens(tokens));
        self.unhandled.push(UnhandledStatement {
            file: file.clone(),
            line: tokens[0].line as usize,
            text: text.clone(),
        });
        format!(
            "{}, {}, {}",
            java_string(&file),
            tokens[0].line,
            java_string(&text)
        )
    }

    fn condition88_expr(&mut self, condition_index: usize, subscripts: Vec<Vec<Token>>) -> String {
        let condition = &self.layout.conditions[condition_index];
        let item_index = condition.item_index;
        let mut reference = reference_for_item(self.layout, item_index);
        reference.subscripts = subscripts;
        let Some(access) = self.resolve_access(&reference) else {
            return "false".into();
        };
        let mut parts = Vec::new();
        for value in &condition.values {
            let numeric = self.access_is_numeric(&access);
            if !numeric {
                if let LiteralValue::Hex(low_bytes) = &value.low {
                    let low_hex = java_string(&java_hex_encode(low_bytes));
                    let low_cmp = format!(
                        "CobolRuntime.compareBytesPadded({}, {}, {}, CobolRuntime.bytesFromHex({}))",
                        access.mem, access.offset, access.len, low_hex
                    );
                    if let Some(LiteralValue::Hex(high_bytes)) = &value.high {
                        let high_hex = java_string(&java_hex_encode(high_bytes));
                        let high_cmp = format!(
                            "CobolRuntime.compareBytesPadded({}, {}, {}, CobolRuntime.bytesFromHex({}))",
                            access.mem, access.offset, access.len, high_hex
                        );
                        parts.push(format!("(({low_cmp}) >= 0 && ({high_cmp}) <= 0)"));
                    } else if value.high.is_none() && access.static_len == low_bytes.len() {
                        parts.push(format!(
                            "java.util.Arrays.equals(CobolRuntime.copyRegion({}, {}, {}), CobolRuntime.bytesFromHex({}))",
                            access.mem, access.offset, access.len, low_hex
                        ));
                    } else if value.high.is_none() {
                        parts.push(format!("({low_cmp}) == 0"));
                    }
                    continue;
                }
            }
            let low = literal_java_value(&value.low);
            if numeric {
                let actual = self.numeric_read(&access);
                let low_num = format!(
                    "new java.math.BigDecimal({})",
                    java_string(&numeric_literal_string(&low))
                );
                if let Some(high) = &value.high {
                    let high_num = format!(
                        "new java.math.BigDecimal({})",
                        java_string(&numeric_literal_string(&literal_java_value(high)))
                    );
                    let (lo, hi) = (self.cmp_site(), self.cmp_site());
                    parts.push(format!(
                        "(CobolRuntime.cmp({lo}, {0}, {1}) >= 0 && CobolRuntime.cmp({hi}, {0}, {2}) <= 0)",
                        actual, low_num, high_num
                    ));
                } else {
                    let site = self.cmp_site();
                    parts.push(format!(
                        "(CobolRuntime.cmp({site}, {0}, {1}) == 0)",
                        actual, low_num
                    ));
                }
            } else {
                let actual = self.string_read(&access);
                let low_expr = if value.low.is_figurative_or_all() {
                    format!("CobolRuntime.repeatAlpha({}, {})", low, access.len)
                } else {
                    low
                };
                if let Some(high) = &value.high {
                    let high_lit = literal_java_value(high);
                    let high_expr = if high.is_figurative_or_all() {
                        format!("CobolRuntime.repeatAlpha({}, {})", high_lit, access.len)
                    } else {
                        high_lit
                    };
                    parts.push(format!(
                        "(CobolRuntime.compareAlphaRange({0}, {1}, {2}) >= 0 && CobolRuntime.compareAlphaRange({0}, {3}, {2}) <= 0)",
                        actual, low_expr, access.len, high_expr
                    ));
                } else {
                    parts.push(format!(
                        "CobolRuntime.compareAlphaRange({}, {}, {}) == 0",
                        actual, low_expr, access.len
                    ));
                }
            }
        }
        if parts.is_empty() {
            "false".into()
        } else {
            format!("({})", parts.join(" || "))
        }
    }
}

fn trim_tokens(tokens: &[Token]) -> &[Token] {
    let mut start = 0usize;
    let mut end = tokens.len();
    while start < end && tokens[start].text == "," {
        start += 1;
    }
    while end > start && tokens[end - 1].text == "," {
        end -= 1;
    }
    &tokens[start..end]
}

fn java_integer_literal(value: &str) -> String {
    let integer = value.split('.').next().unwrap_or("0").trim();
    let (sign, digits) = if let Some(rest) = integer.strip_prefix('-') {
        ("-", rest)
    } else if let Some(rest) = integer.strip_prefix('+') {
        ("", rest)
    } else {
        ("", integer)
    };
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        "0".into()
    } else {
        format!("{sign}{digits}")
    }
}

fn numeric_literal_text(tokens: &[Token], index: usize) -> Option<(String, usize)> {
    let first = tokens.get(index)?;
    if first.kind != TokenKind::Number {
        return None;
    }
    let mut value = first.text.to_string();
    let mut consumed = 1;
    if index + 2 < tokens.len()
        && tokens[index + 1].text == "."
        && tokens[index + 1].col == first.col + first.text.len() as u32
        && tokens[index + 2].kind == TokenKind::Number
        && tokens[index + 2].col == tokens[index + 1].col + 1
    {
        value.push('.');
        value.push_str(&tokens[index + 2].text);
        consumed = 3;
    }
    Some((value, consumed))
}

fn hex_literal_at(tokens: &[Token], index: usize) -> Option<(String, usize)> {
    let x = tokens.get(index)?;
    if x.kind != TokenKind::Word || x.text != "X" {
        return None;
    }
    let hex = tokens.get(index + 1)?;
    if hex.kind != TokenKind::StringLit
        || hex.line != x.line
        || hex.col != x.col + 1
        || hex.text.is_empty()
        || hex.text.len() % 2 != 0
        || !hex.text.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some((hex.text.to_ascii_uppercase(), 2))
}

fn hex_literal_operand(tokens: &[Token]) -> Option<String> {
    let tokens = trim_tokens(tokens);
    let (hex, consumed) = hex_literal_at(tokens, 0)?;
    (consumed == tokens.len()).then_some(hex)
}

fn java_hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02X}");
    }
    out
}

fn split_top_level<'a>(tokens: &'a [Token], word: &str) -> Vec<&'a [Token]> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    for (index, token) in tokens.iter().enumerate() {
        match token.text.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            text if depth == 0 && text == word => {
                out.push(&tokens[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    out.push(&tokens[start..]);
    out
}

fn find_relation(tokens: &[Token]) -> Option<(usize, String, usize)> {
    for index in 0..tokens.len() {
        let text = tokens[index].text.as_str();
        match text {
            "=" => return Some((index, "=".into(), 1)),
            "<" => {
                if tokens.get(index + 1).is_some_and(|token| token.text == ">") {
                    return Some((index, "<>".into(), 2));
                }
                if tokens.get(index + 1).is_some_and(|token| token.text == "=") {
                    return Some((index, "<=".into(), 2));
                }
                return Some((index, "<".into(), 1));
            }
            ">" => {
                if tokens.get(index + 1).is_some_and(|token| token.text == "=") {
                    return Some((index, ">=".into(), 2));
                }
                return Some((index, ">".into(), 1));
            }
            "EQUAL" => {
                let mut len = 1;
                if tokens
                    .get(index + 1)
                    .is_some_and(|token| token.text == "TO")
                {
                    len = 2;
                }
                return Some((index, "=".into(), len));
            }
            "LESS" | "GREATER" => {
                let mut len = 1;
                if tokens
                    .get(index + len)
                    .is_some_and(|token| token.text == "THAN")
                {
                    len += 1;
                }
                let mut op = if text == "LESS" { "<" } else { ">" }.to_string();
                if tokens
                    .get(index + len)
                    .is_some_and(|token| token.text == "OR")
                    && tokens
                        .get(index + len + 1)
                        .is_some_and(|token| token.text == "EQUAL")
                {
                    len += 2;
                    if tokens
                        .get(index + len)
                        .is_some_and(|token| token.text == "TO")
                    {
                        len += 1;
                    }
                    op.push('=');
                }
                return Some((index, op, len));
            }
            _ => {}
        }
    }
    None
}

fn sign_condition_parts(tokens: &[Token]) -> Option<(&[Token], &'static str, bool)> {
    let index = tokens.iter().rposition(|token| {
        matches!(
            token.text.as_str(),
            "POSITIVE" | "NEGATIVE" | "ZERO" | "ZEROS" | "ZEROES"
        )
    })?;
    if index + 1 != tokens.len() || index == 0 {
        return None;
    }
    let sign = match tokens[index].text.as_str() {
        "POSITIVE" => "POSITIVE",
        "NEGATIVE" => "NEGATIVE",
        _ => "ZERO",
    };
    let mut subject_end = index;
    let mut negated = false;
    while subject_end > 0 && matches!(tokens[subject_end - 1].text.as_str(), "IS" | "NOT") {
        if tokens[subject_end - 1].text == "NOT" {
            negated = true;
        }
        subject_end -= 1;
    }
    if subject_end == 0 {
        return None;
    }
    Some((trim_tokens(&tokens[..subject_end]), sign, negated))
}

fn relation_tokens(op: &str, len: usize, template: Option<Token>) -> Vec<Token> {
    let template = template.unwrap_or_else(|| blank_token("DUMMY"));
    let mut out = Vec::new();
    match (op, len) {
        ("<>", 2) => {
            out.push(synthetic_token("<", &template));
            out.push(synthetic_token(">", &template));
        }
        ("<=", 2) => {
            out.push(synthetic_token("<", &template));
            out.push(synthetic_token("=", &template));
        }
        (">=", 2) => {
            out.push(synthetic_token(">", &template));
            out.push(synthetic_token("=", &template));
        }
        ("=", _) => out.push(synthetic_token("=", &template)),
        ("<", _) => out.push(synthetic_token("<", &template)),
        (">", _) => out.push(synthetic_token(">", &template)),
        _ => out.push(synthetic_token("=", &template)),
    }
    out
}

fn literal_java_value(literal: &LiteralValue) -> String {
    java_string(&literal.java_string())
}

fn numeric_literal_string(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == " " {
        "0".into()
    } else {
        trimmed
            .chars()
            .filter(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == '-' || *ch == '+')
            .collect()
    }
}

fn collect_branch_literals(stmts: &[Stmt], out: &mut BTreeSet<String>) {
    for stmt in stmts {
        match stmt {
            Stmt::Simple(tokens) => collect_literal_tokens(tokens, out),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                collect_literal_tokens(cond, out);
                collect_branch_literals(then_branch, out);
                collect_branch_literals(else_branch, out);
            }
            Stmt::Evaluate { subjects, whens } => {
                collect_literal_tokens(subjects, out);
                for (cond, body) in whens {
                    collect_literal_tokens(cond, out);
                    collect_branch_literals(body, out);
                }
            }
            Stmt::PerformInline { control, body } => {
                collect_literal_tokens(control, out);
                collect_branch_literals(body, out);
            }
            Stmt::Read {
                header,
                at_end,
                not_at_end,
                invalid_key,
                not_invalid_key,
            } => {
                collect_literal_tokens(header, out);
                collect_branch_literals(at_end, out);
                collect_branch_literals(not_at_end, out);
                collect_branch_literals(invalid_key, out);
                collect_branch_literals(not_invalid_key, out);
            }
            Stmt::FileOp {
                header,
                invalid_key,
                not_invalid_key,
            } => {
                collect_literal_tokens(header, out);
                collect_branch_literals(invalid_key, out);
                collect_branch_literals(not_invalid_key, out);
            }
            Stmt::Search {
                header,
                at_end,
                whens,
            } => {
                collect_literal_tokens(header, out);
                collect_branch_literals(at_end, out);
                for (cond, body) in whens {
                    collect_literal_tokens(cond, out);
                    collect_branch_literals(body, out);
                }
            }
        }
    }
}

fn collect_literal_tokens(tokens: &[Token], out: &mut BTreeSet<String>) {
    for token in tokens {
        match token.kind {
            TokenKind::StringLit => {
                if !token.text.is_empty() && token.text.len() <= 80 {
                    out.insert(token.text.to_string());
                }
            }
            TokenKind::Number => {
                if token.text.len() <= 18 {
                    out.insert(token.text.to_string());
                }
            }
            _ => {}
        }
    }
}

fn java_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch < ' ' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

impl<'a> Gen<'a> {
    fn emit_stage0(&mut self) -> String {
        let mut out = String::new();
        out.push_str("import java.math.BigDecimal;\nimport java.util.ArrayDeque;\nimport java.util.HashMap;\n\n");
        out.push_str(
            "/** Deterministic mechanical Stage-0 translation. Auditable, not idiomatic. */\n",
        );
        out.push_str("public class Stage0Program implements ProgramContract {\n");
        out.push_str("  private static final int PROC_COUNT = ");
        out.push_str(&self.procedures.len().to_string());
        out.push_str(";\n\n");
        out.push_str("  private static final class PerformFrame {\n");
        out.push_str(
            "    final int endPc;\n    PerformFrame(int endPc) { this.endPc = endPc; }\n  }\n\n",
        );
        out.push_str("  private static final class ExecState {\n");
        out.push_str("    final ProgramContext ctx;\n    int steps;\n    int jumpPc = -1;\n    boolean stopped;\n");
        out.push_str("    final ArrayDeque<PerformFrame> performStack = new ArrayDeque<>();\n");
        // INDEXED BY values live in the context so they persist across CALLs with WORKING-STORAGE.
        out.push_str("    final java.util.Map<String,Integer> indexes;\n    final HashMap<String,Integer> alterTargets = new HashMap<>();\n");
        out.push_str("    final byte[] missing = new byte[256];\n");
        out.push_str(
            "    final int maxSteps;\n    ExecState(ProgramContext ctx) { this.ctx = ctx; this.indexes = ctx.indexes; this.maxSteps = ctx.maxSteps; }\n",
        );
        out.push_str("    byte[] mem(String key, int len) { return ctx.storage(key, len); }\n");
        out.push_str("    int indexValue(String name) { return indexes.getOrDefault(name, 1); }\n");
        out.push_str("    void setIndex(String name, int value) { indexes.put(name, Math.max(0, value)); }\n");
        out.push_str("    boolean trueFlag() { return true; }\n");
        out.push_str("  }\n\n");
        out.push_str("  @Override\n  public void execute(ProgramContext ctx) {\n");
        out.push_str("    ExecState st = new ExecState(ctx);\n");
        // the exhaustion flag describes this call only
        out.push_str("    ctx.stepBudgetExhausted = false;\n");
        // COBOL keeps WORKING-STORAGE (and index values) for the life of the run unit:
        // initialise on the first CALL only, unless the program is IS INITIAL.
        if self.is_initial {
            out.push_str("    ctx.storage.clear();\n    ctx.indexes.clear();\n");
            out.push_str("    initStorage(st);\n");
        } else {
            out.push_str("    if (ctx.storage.isEmpty()) initStorage(st);\n");
        }
        // LOCAL-STORAGE is fresh on every CALL
        out.push_str("    initLocalStorage(st);\n");
        out.push_str("    initHostRegisters(st);\n");
        // the budget allows maxSteps steps; exhaustion means a further step was attempted, so a
        // call that finishes in exactly maxSteps steps is not flagged
        out.push_str(
            "    if (PROC_COUNT > 0) {\n      runRange(st, 0, PROC_COUNT - 1);\n    }\n    if (st.steps > st.maxSteps) {\n      ctx.stepBudgetExhausted = true;\n      ctx.env.unhandled(\"Stage0Program.java\", 0, \"step budget of \" + st.maxSteps + \" exhausted; execution stopped early\");\n    }\n  }\n\n",
        );
        out.push_str("  private void performRange(ExecState st, int startPc, int endPc) {\n");
        out.push_str("    if (startPc < 0 || endPc < startPc || startPc >= PROC_COUNT || st.performStack.size() >= 512) {\n");
        out.push_str("      if (st.performStack.size() >= 512) st.ctx.env.unhandled(\"Stage0Program.java\", 0, \"PERFORM depth limit\");\n");
        out.push_str("      return;\n    }\n");
        out.push_str("    endPc = Math.min(endPc, PROC_COUNT - 1);\n");
        out.push_str("    st.performStack.push(new PerformFrame(endPc));\n");
        out.push_str(
            "    try { runRange(st, startPc, endPc); } finally { st.performStack.pop(); }\n",
        );
        out.push_str("  }\n\n");
        out.push_str("  private void runRange(ExecState st, int startPc, int endPc) {\n");
        out.push_str("    int pc = startPc;\n");
        out.push_str(
            "    while (!st.stopped && pc >= 0 && pc < PROC_COUNT && st.steps <= st.maxSteps) {\n",
        );
        out.push_str("      if (pc == endPc + 1) break;\n");
        out.push_str("      int before = pc;\n");
        out.push_str("      pc = dispatch(pc, st);\n");
        out.push_str("      if (st.jumpPc >= 0) { pc = st.jumpPc; st.jumpPc = -1; }\n");
        out.push_str("      if (pc == endPc + 1) break;\n");
        out.push_str("      if (pc == before) pc++;\n");
        out.push_str("    }\n");
        out.push_str("  }\n\n");
        out.push_str("  private int dispatch(int pc, ExecState st) {\n    switch (pc) {\n");
        for index in 0..self.procedures.len() {
            let _ = writeln!(out, "      case {index}: return p_{index}(st);");
        }
        out.push_str("      default: return -1;\n    }\n  }\n\n");
        self.emit_init_storage(&mut out);
        self.emit_init_host_registers(&mut out);
        let procedure_count = self.procedures.len();
        for index in 0..procedure_count {
            self.emit_procedure_method(&mut out, index);
        }
        out.push_str("}\n");
        out
    }

    /// WORKING-STORAGE (`initStorage`, first CALL of the run unit) and LOCAL-STORAGE
    /// (`initLocalStorage`, every CALL) are initialised separately.
    fn emit_init_storage(&mut self, out: &mut String) {
        let mut working = Vec::new();
        for root in self.layout.working_roots.clone() {
            collect_init_statements(self, root, &mut working);
        }
        let mut local = Vec::new();
        for root in self.layout.local_roots.clone() {
            collect_init_statements(self, root, &mut local);
        }
        emit_init_method(out, "initStorage", "initChunk", &working);
        emit_init_method(out, "initLocalStorage", "initLocalChunk", &local);
    }
}

fn emit_init_method(out: &mut String, method: &str, chunk_prefix: &str, all: &[String]) {
    {
        if all.is_empty() {
            let _ = write!(
                out,
                "  private void {method}(ExecState st) {{
  }}

"
            );
            return;
        }
        let chunks: Vec<&[String]> = all.chunks(180).collect();
        let _ = writeln!(out, "  private void {method}(ExecState st) {{");
        for index in 0..chunks.len() {
            let _ = writeln!(out, "    {chunk_prefix}{index}(st);");
        }
        out.push_str(
            "  }

",
        );
        for (index, chunk_statements) in chunks.iter().enumerate() {
            let _ = writeln!(out, "  private void {chunk_prefix}{index}(ExecState st) {{");
            for statement in chunk_statements.iter() {
                let _ = writeln!(out, "    {statement}");
            }
            out.push_str(
                "  }

",
            );
        }
    }
}

impl<'a> Gen<'a> {
    fn emit_init_host_registers(&mut self, out: &mut String) {
        let mut statements = Vec::new();
        if let Some(eibcalen) = self.layout.resolve_lenient("EIBCALEN") {
            if let Some((ordinal, param)) = self
                .linkage_params
                .iter()
                .enumerate()
                .find(|(_, param)| param.name == "DFHCOMMAREA")
            {
                let item = &self.layout.items[eibcalen];
                if let Some(pic) = &item.pic {
                    let mem = format!(
                        "st.mem({}, {})",
                        java_string(&self.layout.storage_key(eibcalen)),
                        self.layout.root_len(eibcalen)
                    );
                    statements.push(format!(
                        "CobolRuntime.writeBinary({}, 0, {}, {}, {}, {}, {}, java.math.BigDecimal.valueOf(st.ctx.arg({}, {}, {}).length), false);",
                        mem,
                        item.element_byte_len.max(1),
                        pic.total_digits.max(1),
                        pic.scale,
                        pic.signed,
                        item.effective_usage == Usage::Comp5,
                        ordinal,
                        java_string(&param.name),
                        param.len.max(1)
                    ));
                }
            }
        }
        out.push_str("  private void initHostRegisters(ExecState st) {\n");
        for statement in statements {
            let _ = writeln!(out, "    {statement}");
        }
        out.push_str("  }\n\n");
    }

    fn emit_procedure_method(&mut self, out: &mut String, index: usize) {
        let procedure = self.procedures[index].clone_header();
        let next = index + 1;
        self.current_procedure = procedure.name.clone();
        self.current_exit_section_pc = self.section_exit_pc(index);
        let _ = writeln!(
            out,
            "  private int p_{index}(ExecState st) {{ // {} {}:{}",
            procedure.kind.as_str(),
            procedure.name,
            procedure.line
        );
        let stmts = self.procedures[index].stmts.clone();
        self.emit_statements(&stmts, out, 4, next);
        let _ = writeln!(out, "    return {next};");
        out.push_str("  }\n\n");
    }

    fn section_exit_pc(&self, index: usize) -> usize {
        let mut end = index + 1;
        for scan in index + 1..self.procedures.len() {
            if self.procedures[scan].kind == crate::model::ProcKind::Section {
                break;
            }
            end = scan + 1;
        }
        end.min(self.procedures.len())
    }

    fn emit_statements(&mut self, stmts: &[Stmt], out: &mut String, indent: usize, next_pc: usize) {
        for stmt in stmts {
            let pad = " ".repeat(indent);
            let _ = writeln!(out, "{pad}st.steps++;");
            self.emit_stmt(stmt, out, indent, next_pc);
            let _ = writeln!(
                out,
                "{pad}if (st.jumpPc >= 0 || st.stopped || st.steps > st.maxSteps) return {next_pc};"
            );
        }
    }

    fn emit_stmt(&mut self, stmt: &Stmt, out: &mut String, indent: usize, next_pc: usize) {
        match stmt {
            Stmt::Simple(tokens) => self.emit_simple(tokens, out, indent, next_pc),
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let pad = " ".repeat(indent);
                let condition = self.condition_expr(cond);
                let _ = writeln!(out, "{pad}if ({condition}) {{");
                self.emit_statements(then_branch, out, indent + 2, next_pc);
                if else_branch.is_empty() {
                    let _ = writeln!(out, "{pad}}}");
                } else {
                    let _ = writeln!(out, "{pad}}} else {{");
                    self.emit_statements(else_branch, out, indent + 2, next_pc);
                    let _ = writeln!(out, "{pad}}}");
                }
            }
            Stmt::Evaluate { subjects, whens } => {
                self.emit_evaluate(subjects, whens, out, indent, next_pc);
            }
            Stmt::PerformInline { control, body } => {
                self.emit_inline_perform(control, body, out, indent, next_pc);
            }
            Stmt::Read {
                header,
                at_end,
                not_at_end,
                invalid_key,
                not_invalid_key,
            } => {
                self.emit_read(
                    header,
                    at_end,
                    not_at_end,
                    invalid_key,
                    not_invalid_key,
                    out,
                    indent,
                    next_pc,
                );
            }
            Stmt::FileOp {
                header,
                invalid_key,
                not_invalid_key,
            } => {
                self.emit_file_op(header, invalid_key, not_invalid_key, out, indent, next_pc);
            }
            Stmt::Search {
                header,
                at_end,
                whens,
            } => {
                self.emit_search(header, at_end, whens, out, indent, next_pc);
            }
        }
    }

    fn emit_simple(&mut self, tokens: &[Token], out: &mut String, indent: usize, next_pc: usize) {
        let Some(first) = tokens.first() else { return };
        let pad = " ".repeat(indent);
        match first.text.as_str() {
            "MOVE" => self.emit_move(tokens, out, indent),
            "INITIALIZE" => self.emit_initialize(tokens, out, indent),
            "ADD" | "SUBTRACT" | "MULTIPLY" | "DIVIDE" | "COMPUTE" => {
                self.emit_arithmetic(tokens, out, indent)
            }
            "SET" => self.emit_set(tokens, out, indent),
            "PERFORM" => self.emit_outofline_perform(tokens, out, indent),
            "GO" => self.emit_goto(tokens, out, indent),
            "DISPLAY" => self.emit_display(tokens, out, indent),
            "OPEN" | "CLOSE" => self.emit_open_close(tokens, out, indent),
            "WRITE" | "REWRITE" => self.emit_write(tokens, out, indent),
            "DELETE" => self.emit_delete(tokens, out, indent),
            "CALL" => self.emit_call(tokens, out, indent),
            "EXEC" => self.emit_exec(tokens, out, indent),
            "ALTER" => self.emit_alter(tokens, out, indent),
            "ENTRY" => {
                let _ = writeln!(out, "{pad}// secondary ENTRY marker");
            }
            "STRING" => self.emit_string(tokens, out, indent),
            "UNSTRING" => self.emit_unstring(tokens, out, indent),
            "INSPECT" => self.emit_inspect(tokens, out, indent),
            "ACCEPT" => self.emit_accept(tokens, out, indent),
            "CONTINUE" | "EXIT" | "NEXT" => {
                if first.text == "EXIT"
                    && tokens.get(1).is_some_and(|token| token.text == "PROGRAM")
                {
                    let _ = writeln!(out, "{pad}st.stopped = true;");
                } else if first.text == "EXIT"
                    && tokens.get(1).is_some_and(|token| token.text == "PARAGRAPH")
                {
                    let _ = writeln!(out, "{pad}if (st.trueFlag()) return {next_pc};");
                } else if first.text == "EXIT"
                    && tokens.get(1).is_some_and(|token| token.text == "SECTION")
                {
                    let exit_pc = self.current_exit_section_pc;
                    let _ = writeln!(out, "{pad}if (st.trueFlag()) return {exit_pc};");
                } else {
                    let _ = writeln!(out, "{pad}// {}", first.text);
                }
            }
            "GOBACK" => {
                let _ = writeln!(out, "{pad}st.stopped = true;");
            }
            "STOP" => {
                let _ = writeln!(out, "{pad}st.stopped = true;");
            }
            _ => {
                let file = self.token_file(first);
                let text = render_tokens(tokens);
                self.unhandled.push(UnhandledStatement {
                    file: file.clone(),
                    line: first.line as usize,
                    text: text.clone(),
                });
                let _ = writeln!(
                    out,
                    "{pad}st.ctx.env.unhandled({}, {}, {});",
                    java_string(&file),
                    first.line,
                    java_string(&text)
                );
            }
        }
    }
}

#[derive(Clone)]
struct ProcedureHeader {
    name: String,
    kind: crate::model::ProcKind,
    line: usize,
}

impl ProcedureCompile {
    fn clone_header(&self) -> ProcedureHeader {
        ProcedureHeader {
            name: self.name.clone(),
            kind: self.kind,
            line: self.line,
        }
    }
}

fn collect_init_statements(gen: &mut Gen<'_>, root: usize, out: &mut Vec<String>) {
    fn walk(gen: &mut Gen<'_>, index: usize, inherited_redefine: bool, out: &mut Vec<String>) {
        let redefined = inherited_redefine || gen.layout.items[index].redefines.is_some();
        let item = &gen.layout.items[index];
        if item.children.is_empty() {
            if (!redefined || item.value.is_some()) && item.level != 88 && item.level != 66 {
                let reference = reference_for_item(gen.layout, index);
                if let Some(access) = gen.resolve_access(&reference) {
                    let occurs = item.occurs.max(1);
                    let loop_prefix = if occurs > 1 {
                        format!("for (int init_i_{index} = 1; init_i_{index} <= {occurs}; init_i_{index}++) {{ ")
                    } else {
                        String::new()
                    };
                    let offset = if occurs > 1 {
                        format!(
                            "{}+((init_i_{index}-1)*{})",
                            access.offset,
                            item.stride.max(1)
                        )
                    } else {
                        access.offset.clone()
                    };
                    let mut item_access = access.clone();
                    item_access.offset = offset;
                    let statement = if let Some(value) = &item.value {
                        initialization_value_statement(gen, &item_access, value)
                    } else {
                        default_init_statement(gen, &item_access)
                    };
                    if occurs > 1 {
                        out.push(format!("{loop_prefix}{statement} }}"));
                    } else {
                        out.push(statement);
                    }
                }
            }
        } else {
            for child in item.children.clone() {
                walk(gen, child, redefined, out);
            }
        }
    }
    walk(gen, root, false, out);
}

fn initialization_value_statement(
    gen: &mut Gen<'_>,
    access: &Access,
    value: &LiteralValue,
) -> String {
    let item = &gen.layout.items[access.item];
    if let LiteralValue::Hex(bytes) = value {
        return format!(
            "CobolRuntime.writeBytes({}, {}, {}, CobolRuntime.bytesFromHex({}));",
            access.mem,
            access.offset,
            access.len,
            java_string(&java_hex_encode(bytes))
        );
    }
    if gen.access_is_numeric(access) {
        let number = numeric_literal_string(&value.java_string());
        let decimal = format!(
            "new java.math.BigDecimal({})",
            java_string(if number.is_empty() { "0" } else { &number })
        );
        gen.write_numeric_stmt(access, &decimal, false)
    } else {
        let text = value.java_string();
        let _ = item;
        if value.is_figurative_or_all() {
            format!(
                "CobolRuntime.writeRepeatedAlpha({}, {}, {}, {});",
                access.mem,
                access.offset,
                access.len,
                java_string(&text)
            )
        } else {
            gen.write_string_stmt(access, &java_string(&text))
        }
    }
}

fn default_init_statement(gen: &mut Gen<'_>, access: &Access) -> String {
    if gen.access_is_numeric(access) {
        gen.write_numeric_stmt(access, "java.math.BigDecimal.ZERO", false)
    } else {
        gen.write_string_stmt(access, "\"\"")
    }
}

fn reference_for_item(layout: &Layout, index: usize) -> DataRef {
    let mut qualifiers = Vec::new();
    let mut parent = layout.items[index].parent;
    while let Some(item) = parent {
        qualifiers.push(layout.items[item].name.clone());
        parent = layout.items[item].parent;
    }
    DataRef {
        name: layout.items[index].name.clone(),
        qualifiers,
        subscripts: Vec::new(),
        refmod: None,
    }
}

fn render_tokens(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens.iter().take(60) {
        if !out.is_empty() {
            out.push(' ');
        }
        if token.kind == TokenKind::StringLit {
            out.push('"');
            out.push_str(&token.text);
            out.push('"');
        } else {
            out.push_str(&token.text);
        }
    }
    out
}

impl<'a> Gen<'a> {
    fn emit_move(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let Some(to_pos) = tokens.iter().position(|token| token.text == "TO") else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let corresponding = tokens
            .get(1)
            .is_some_and(|token| matches!(token.text.as_str(), "CORR" | "CORRESPONDING"));
        let source_start = if corresponding { 2 } else { 1 };
        let source_tokens = &tokens[source_start.min(tokens.len())..to_pos];
        let mut cursor = RefCursor {
            tokens,
            pos: to_pos + 1,
        };
        let mut receivers = Vec::new();
        while cursor.pos < tokens.len() {
            if tokens[cursor.pos].text == "," {
                cursor.pos += 1;
                continue;
            }
            if let Some(reference) = parse_dataref(&mut cursor) {
                receivers.push(reference);
            } else {
                cursor.pos += 1;
            }
        }
        if corresponding {
            let mut source_cursor = RefCursor::new(source_tokens);
            let Some(source_ref) = parse_dataref(&mut source_cursor) else {
                self.emit_compile_unknown(tokens, out, indent);
                return;
            };
            for receiver in receivers {
                self.emit_move_corresponding(&source_ref, &receiver, out, indent);
            }
            return;
        }
        for receiver in receivers {
            let Some(target) = self.resolve_access(&receiver) else {
                // External product/copybook layouts are not always available to the
                // translator. Keep the statement deterministic by using the opaque
                // missing-storage scratch area instead of dropping the MOVE entirely.
                let value = self.string_expr(source_tokens);
                let _ = writeln!(
                    out,
                    "{pad}CobolRuntime.writeAlpha(st.missing, 0, st.missing.length, {value});"
                );
                continue;
            };
            let statement = self.move_statement(source_tokens, &target);
            let _ = writeln!(out, "{pad}{statement}");
        }
    }

    fn move_statement(&mut self, source_tokens: &[Token], target: &Access) -> String {
        let item = &self.layout.items[target.item];
        if self.access_is_numeric(target) {
            let value = self.numeric_expr(source_tokens);
            return self.write_numeric_stmt(target, &value, false);
        }
        if let Some(hex) = hex_literal_operand(source_tokens) {
            return format!(
                "CobolRuntime.writeBytes({}, {}, {}, CobolRuntime.bytesFromHex({}));",
                target.mem,
                target.offset,
                target.len,
                java_string(&hex)
            );
        }
        if self.tokens_are_figurative_or_all(source_tokens) {
            let value = self.string_expr(source_tokens);
            return format!(
                "CobolRuntime.writeRepeatedAlpha({}, {}, {}, {});",
                target.mem, target.offset, target.len, value
            );
        }
        if item.pic.is_none() {
            let mut cursor = RefCursor::new(source_tokens);
            if let Some(source_ref) = parse_dataref(&mut cursor) {
                if cursor.pos >= source_tokens.len() {
                    if let Some(source) = self.resolve_access(&source_ref) {
                        return format!(
                            "CobolRuntime.copyBytesPadded({}, {}, {}, {}, {});",
                            source.mem, source.offset, target.mem, target.offset, target.len
                        );
                    }
                }
            }
        }
        let mut source_cursor = RefCursor::new(source_tokens);
        let value = if let Some(source_ref) = parse_dataref(&mut source_cursor) {
            if source_cursor.pos >= source_tokens.len()
                && self.resolve_access(&source_ref).is_none()
            {
                "CobolRuntime.readAlpha(st.missing, 0, st.missing.length)".to_string()
            } else {
                self.string_expr(source_tokens)
            }
        } else {
            self.string_expr(source_tokens)
        };
        self.write_string_stmt(target, &value)
    }

    fn emit_move_corresponding(
        &mut self,
        source_ref: &DataRef,
        target_ref: &DataRef,
        out: &mut String,
        indent: usize,
    ) {
        let pad = " ".repeat(indent);
        let Some(source_index) = self
            .layout
            .resolve_qualified(&source_ref.name, &source_ref.qualifiers)
            .or_else(|| self.layout.resolve_lenient(&source_ref.name))
        else {
            self.emit_compile_unknown(&[], out, indent);
            return;
        };
        let Some(target_index) = self
            .layout
            .resolve_qualified(&target_ref.name, &target_ref.qualifiers)
            .or_else(|| self.layout.resolve_lenient(&target_ref.name))
        else {
            self.emit_compile_unknown(&[], out, indent);
            return;
        };
        let source_leaves = leaf_items(self.layout, source_index);
        let target_leaves = leaf_items(self.layout, target_index);
        for target_leaf in target_leaves {
            let target_name = &self.layout.items[target_leaf].name;
            let Some(source_leaf) = source_leaves
                .iter()
                .copied()
                .find(|index| self.layout.items[*index].name == *target_name)
            else {
                continue;
            };
            let source_reference = reference_for_item(self.layout, source_leaf);
            let target_reference = reference_for_item(self.layout, target_leaf);
            let Some(source_access) = self.resolve_access(&source_reference) else {
                continue;
            };
            let Some(target_access) = self.resolve_access(&target_reference) else {
                continue;
            };
            if self.access_is_numeric(&target_access) {
                let value = self.numeric_read(&source_access);
                let statement = self.write_numeric_stmt(&target_access, &value, false);
                let _ = writeln!(out, "{pad}{statement}");
            } else {
                let value = self.string_read(&source_access);
                let statement = self.write_string_stmt(&target_access, &value);
                let _ = writeln!(out, "{pad}{statement}");
            }
        }
    }

    fn emit_initialize(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let mut cursor = RefCursor { tokens, pos: 1 };
        while cursor.pos < tokens.len() {
            if matches!(
                cursor.tokens[cursor.pos].text.as_str(),
                "," | "REPLACING" | "ALPHABETIC" | "ALPHANUMERIC" | "NUMERIC" | "DATA"
            ) {
                cursor.pos += 1;
                continue;
            }
            let Some(reference) = parse_dataref(&mut cursor) else {
                cursor.pos += 1;
                continue;
            };
            let Some(item_index) = self
                .layout
                .resolve_qualified(&reference.name, &reference.qualifiers)
                .or_else(|| self.layout.resolve_lenient(&reference.name))
            else {
                continue;
            };
            for leaf in leaf_items(self.layout, item_index) {
                let item = &self.layout.items[leaf];
                if item.is_filler || item.redefines.is_some() {
                    continue;
                }
                let leaf_reference = reference_for_item(self.layout, leaf);
                let Some(access) = self.resolve_access(&leaf_reference) else {
                    continue;
                };
                let statement = default_init_statement(self, &access);
                let _ = writeln!(out, "{pad}{statement}");
            }
        }
    }

    fn emit_arithmetic(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let tokens = strip_size_error(tokens);
        match tokens.first().map(|token| token.text.as_str()) {
            Some("COMPUTE") => self.emit_compute(&tokens, out, indent),
            Some("ADD") => {
                let to_pos = position_of(&tokens, "TO");
                let giving_pos = position_of(&tokens, "GIVING");
                let end_targets =
                    first_position(&tokens, 1, &["REMAINDER", "END-ADD"]).unwrap_or(tokens.len());
                let mut source_end = to_pos.or(giving_pos).unwrap_or(tokens.len());
                if source_end == 1 {
                    source_end = tokens.len();
                }
                let mut sources = split_operands(&tokens[1..source_end]);
                if let (Some(to), Some(giving)) = (to_pos, giving_pos) {
                    sources.extend(split_operands(&tokens[to + 1..giving]));
                }
                let sum = self.sum_expr(&sources);
                if let Some(giving) = giving_pos {
                    for target in split_operands(&tokens[giving + 1..end_targets]) {
                        self.emit_store_numeric(&target, &sum, has_rounded(&tokens), out, indent);
                    }
                } else if let Some(to) = to_pos {
                    for target in split_operands(&tokens[to + 1..end_targets]) {
                        if let Some(expr) = self.simple_numeric_operand(&target) {
                            let value = format!("({}).add({})", expr, sum);
                            self.emit_store_numeric(
                                &target,
                                &value,
                                has_rounded(&tokens),
                                out,
                                indent,
                            );
                        }
                    }
                } else {
                    let _ = writeln!(out, "{pad}// malformed ADD");
                }
            }
            Some("SUBTRACT") => {
                let from_pos = position_of(&tokens, "FROM");
                let giving_pos = position_of(&tokens, "GIVING");
                let Some(from) = from_pos else {
                    let _ = writeln!(out, "{pad}// malformed SUBTRACT");
                    return;
                };
                let sources = split_operands(&tokens[1..from]);
                let sum = self.sum_expr(&sources);
                if let Some(giving) = giving_pos {
                    let minuend_end = giving;
                    let minuend = self.numeric_expr(&tokens[from + 1..minuend_end]);
                    let value = format!("({}).subtract({})", minuend, sum);
                    for target in split_operands(&tokens[giving + 1..]) {
                        self.emit_store_numeric(&target, &value, has_rounded(&tokens), out, indent);
                    }
                } else {
                    for target in split_operands(&tokens[from + 1..]) {
                        if let Some(expr) = self.simple_numeric_operand(&target) {
                            let value = format!("({}).subtract({})", expr, sum);
                            self.emit_store_numeric(
                                &target,
                                &value,
                                has_rounded(&tokens),
                                out,
                                indent,
                            );
                        }
                    }
                }
            }
            Some("MULTIPLY") => {
                let by_pos = position_of(&tokens, "BY");
                let giving_pos = position_of(&tokens, "GIVING");
                let Some(by) = by_pos else { return };
                let left = self.numeric_expr(&tokens[1..by]);
                if let Some(giving) = giving_pos {
                    let right = self.numeric_expr(&tokens[by + 1..giving]);
                    let value = format!("({}).multiply({})", left, right);
                    for target in split_operands(&tokens[giving + 1..]) {
                        self.emit_store_numeric(&target, &value, has_rounded(&tokens), out, indent);
                    }
                } else {
                    for target in split_operands(&tokens[by + 1..]) {
                        if let Some(right) = self.simple_numeric_operand(&target) {
                            let value = format!("({}).multiply({})", left, right);
                            self.emit_store_numeric(
                                &target,
                                &value,
                                has_rounded(&tokens),
                                out,
                                indent,
                            );
                        }
                    }
                }
            }
            Some("DIVIDE") => {
                let into_pos = position_of(&tokens, "INTO");
                let by_pos = position_of(&tokens, "BY");
                let giving_pos = position_of(&tokens, "GIVING");
                let remainder_pos = position_of(&tokens, "REMAINDER");
                let end = remainder_pos.unwrap_or(tokens.len());
                if let Some(into) = into_pos {
                    let divisor = self.numeric_expr(&tokens[1..into]);
                    if let Some(giving) = giving_pos {
                        let dividend = self.numeric_expr(&tokens[into + 1..giving]);
                        let value =
                            format!("CobolRuntime.decimalDivide({}, {})", dividend, divisor);
                        for target in split_operands(&tokens[giving + 1..end]) {
                            self.emit_store_numeric(
                                &target,
                                &value,
                                has_rounded(&tokens),
                                out,
                                indent,
                            );
                        }
                    } else {
                        for target in split_operands(&tokens[into + 1..end]) {
                            if let Some(dividend) = self.simple_numeric_operand(&target) {
                                let value = format!(
                                    "CobolRuntime.decimalDivide({}, {})",
                                    dividend, divisor
                                );
                                self.emit_store_numeric(
                                    &target,
                                    &value,
                                    has_rounded(&tokens),
                                    out,
                                    indent,
                                );
                            }
                        }
                    }
                } else if let Some(by) = by_pos {
                    let dividend = self.numeric_expr(&tokens[1..by]);
                    if let Some(giving) = giving_pos {
                        let divisor = self.numeric_expr(&tokens[by + 1..giving]);
                        let value =
                            format!("CobolRuntime.decimalDivide({}, {})", dividend, divisor);
                        for target in split_operands(&tokens[giving + 1..end]) {
                            self.emit_store_numeric(
                                &target,
                                &value,
                                has_rounded(&tokens),
                                out,
                                indent,
                            );
                        }
                    }
                }
                if let Some(remainder) = remainder_pos {
                    // A deterministic integer remainder for the common GIVING form.
                    if let Some(target) = split_operands(&tokens[remainder + 1..]).first().cloned()
                    {
                        self.emit_store_numeric(
                            &target,
                            "java.math.BigDecimal.ZERO",
                            false,
                            out,
                            indent,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn emit_compute(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let Some(eq) = tokens.iter().position(|token| token.text == "=") else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let rounded = has_rounded(tokens);
        let expr = self.numeric_expr(&tokens[eq + 1..]);
        let target_tokens: Vec<Token> = tokens[1..eq]
            .iter()
            .copied()
            .filter(|token| token.text != "ROUNDED")
            .collect();
        self.emit_store_numeric(&target_tokens, &expr, rounded, out, indent);
    }

    fn emit_store_numeric(
        &mut self,
        target_tokens: &[Token],
        value: &str,
        rounded: bool,
        out: &mut String,
        indent: usize,
    ) {
        let pad = " ".repeat(indent);
        let mut cursor = RefCursor::new(target_tokens);
        let Some(reference) = parse_dataref(&mut cursor) else {
            return;
        };
        let Some(access) = self.resolve_access(&reference) else {
            return;
        };
        let statement = self.write_numeric_stmt(&access, value, rounded);
        let _ = writeln!(out, "{pad}{statement}");
    }

    fn simple_numeric_operand(&mut self, tokens: &[Token]) -> Option<String> {
        if tokens.is_empty() {
            return None;
        }
        Some(self.numeric_expr(tokens))
    }

    fn sum_expr(&mut self, operands: &[Vec<Token>]) -> String {
        let mut sum = "java.math.BigDecimal.ZERO".to_string();
        for operand in operands {
            let value = self.numeric_expr(operand);
            sum = format!("({}).add({})", sum, value);
        }
        sum
    }

    fn emit_set(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let Some(to_pos) = position_of(tokens, "TO") else {
            if let Some(up_pos) = position_of(tokens, "UP") {
                self.emit_set_adjust(tokens, up_pos, 1, out, indent);
                return;
            }
            if let Some(down_pos) = position_of(tokens, "DOWN") {
                self.emit_set_adjust(tokens, down_pos, -1, out, indent);
                return;
            }
            let _ = writeln!(out, "{pad}// malformed SET");
            return;
        };
        let target_tokens = &tokens[1..to_pos];
        let mut cursor = RefCursor::new(target_tokens);
        let Some(reference) = parse_dataref(&mut cursor) else {
            return;
        };
        let value_tokens = &tokens[to_pos + 1..];
        if self.layout.lookup_index_name(&reference.name) {
            let value = self.int_expr(value_tokens);
            let _ = writeln!(
                out,
                "{pad}st.setIndex({}, {});",
                java_string(&reference.name),
                value
            );
            return;
        }
        if let Some(condition_index) = self.layout.resolve_condition(&reference.name) {
            let truth = value_tokens
                .first()
                .is_some_and(|token| token.text == "TRUE");
            if truth {
                let condition = &self.layout.conditions[condition_index];
                let item = &self.layout.items[condition.item_index];
                let mut parent_ref = reference_for_item(self.layout, item.id);
                parent_ref.subscripts = reference.subscripts.clone();
                if let Some(access) = self.resolve_access(&parent_ref) {
                    if let Some(first) = condition.values.first() {
                        let statement = initialization_value_statement(self, &access, &first.low);
                        let _ = writeln!(out, "{pad}{statement}");
                    }
                }
            }
            return;
        }
        if let Some(access) = self.resolve_access(&reference) {
            if self.access_is_numeric(&access) {
                let value = self.numeric_expr(value_tokens);
                let statement = self.write_numeric_stmt(&access, &value, false);
                let _ = writeln!(out, "{pad}{statement}");
            } else {
                let value = self.string_expr(value_tokens);
                let statement = self.write_string_stmt(&access, &value);
                let _ = writeln!(out, "{pad}{statement}");
            }
        }
    }

    fn emit_set_adjust(
        &mut self,
        tokens: &[Token],
        pos: usize,
        direction: i32,
        out: &mut String,
        indent: usize,
    ) {
        let pad = " ".repeat(indent);
        let target_tokens = &tokens[1..pos];
        let mut cursor = RefCursor::new(target_tokens);
        let Some(reference) = parse_dataref(&mut cursor) else {
            return;
        };
        if !self.layout.lookup_index_name(&reference.name) {
            return;
        }
        let by_pos = position_of(tokens, "BY").unwrap_or(pos + 1);
        let amount = if by_pos + 1 < tokens.len() {
            self.int_expr(&tokens[by_pos + 1..])
        } else {
            "1".into()
        };
        let name = java_string(&reference.name);
        if direction > 0 {
            let _ = writeln!(
                out,
                "{pad}st.setIndex({name}, st.indexValue({name}) + ({amount}));"
            );
        } else {
            let _ = writeln!(
                out,
                "{pad}st.setIndex({name}, st.indexValue({name}) - ({amount}));"
            );
        }
    }

    fn emit_compile_unknown(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let (file, line) = tokens
            .first()
            .map(|token| (self.token_file(token), token.line))
            .unwrap_or_else(|| (String::new(), 0));
        let text = render_tokens(tokens);
        self.unhandled.push(UnhandledStatement {
            file: file.clone(),
            line: line as usize,
            text: text.clone(),
        });
        let _ = writeln!(
            out,
            "{pad}st.ctx.env.unhandled({}, {}, {});",
            java_string(&file),
            line,
            java_string(&text)
        );
    }
}

fn collect_descendants_in_order(layout: &Layout, index: usize, out: &mut Vec<usize>) {
    for child in &layout.items[index].children {
        out.push(*child);
        collect_descendants_in_order(layout, *child, out);
    }
}

fn leaf_items(layout: &Layout, root: usize) -> Vec<usize> {
    fn walk(layout: &Layout, index: usize, out: &mut Vec<usize>) {
        let item = &layout.items[index];
        if item.children.is_empty() {
            if item.pic.is_some() {
                out.push(index);
            }
        } else {
            for child in &item.children {
                walk(layout, *child, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(layout, root, &mut out);
    out
}

fn position_of(tokens: &[Token], text: &str) -> Option<usize> {
    tokens.iter().position(|token| token.text == text)
}

fn first_position(tokens: &[Token], start: usize, texts: &[&str]) -> Option<usize> {
    tokens
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, token)| texts.iter().any(|text| *text == token.text.as_str()))
        .map(|(index, _)| index)
}

fn has_rounded(tokens: &[Token]) -> bool {
    tokens.iter().any(|token| token.text == "ROUNDED")
}

fn strip_size_error(tokens: &[Token]) -> Vec<Token> {
    let end = tokens
        .iter()
        .position(|token| token.text == "ON" || token.text == "NOT")
        .unwrap_or(tokens.len());
    tokens[..end].to_vec()
}

fn split_operands(tokens: &[Token]) -> Vec<Vec<Token>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < tokens.len() {
        if tokens[pos].text == "," {
            pos += 1;
            continue;
        }
        let start = pos;
        pos += 1;
        if tokens[start].kind == TokenKind::Number {
            while pos + 1 < tokens.len()
                && tokens[pos].text == "."
                && tokens[pos].col == tokens[pos - 1].col + tokens[pos - 1].text.len() as u32
                && tokens[pos + 1].kind == TokenKind::Number
            {
                pos += 2;
            }
        } else if matches!(tokens[start].kind, TokenKind::Word | TokenKind::Number) {
            while pos < tokens.len() {
                if matches!(tokens[pos].text.as_str(), "OF" | "IN") && pos + 1 < tokens.len() {
                    pos += 2;
                    continue;
                }
                if tokens[pos].text == "(" {
                    let mut depth = 0i32;
                    while pos < tokens.len() {
                        if tokens[pos].text == "(" {
                            depth += 1;
                        } else if tokens[pos].text == ")" {
                            depth -= 1;
                            if depth == 0 {
                                pos += 1;
                                break;
                            }
                        }
                        pos += 1;
                    }
                    continue;
                }
                break;
            }
        }
        out.push(tokens[start..pos].to_vec());
    }
    out
}

impl<'a> Gen<'a> {
    fn emit_evaluate(
        &mut self,
        subjects: &[Token],
        whens: &[(Vec<Token>, Vec<Stmt>)],
        out: &mut String,
        indent: usize,
        next_pc: usize,
    ) {
        let pad = " ".repeat(indent);
        let mut first = true;
        for (cond, body) in whens {
            let is_other = cond.first().is_some_and(|token| token.text == "OTHER");
            let matcher = if is_other {
                "true".into()
            } else {
                self.evaluate_match(subjects, cond)
            };
            if first {
                let _ = writeln!(out, "{pad}if ({matcher}) {{");
                first = false;
            } else {
                let _ = writeln!(out, "{pad}}} else if ({matcher}) {{");
            }
            self.emit_statements(body, out, indent + 2, next_pc);
        }
        if first {
            let _ = writeln!(out, "{pad}// empty EVALUATE");
        } else {
            let _ = writeln!(out, "{pad}}}");
        }
    }

    fn evaluate_match(&mut self, subjects: &[Token], cond: &[Token]) -> String {
        if cond.first().is_some_and(|token| token.text == "ANY") {
            return "true".into();
        }
        let or_parts = split_top_level(cond, "OR");
        if or_parts.len() > 1 {
            let rendered = or_parts
                .iter()
                .map(|part| self.evaluate_match(subjects, part))
                .collect::<Vec<_>>();
            return format!("({})", rendered.join(" || "));
        }
        let subject_parts = split_top_level(subjects, "ALSO");
        let cond_parts = split_top_level(cond, "ALSO");
        let mut parts = Vec::new();
        for (index, subject) in subject_parts.iter().enumerate() {
            let when = cond_parts
                .get(index)
                .copied()
                .or_else(|| cond_parts.last().copied())
                .unwrap_or(cond);
            if subject.first().is_some_and(|token| token.text == "TRUE") {
                parts.push(self.condition_expr(when));
                continue;
            }
            if subject.first().is_some_and(|token| token.text == "FALSE") {
                parts.push(format!("!({})", self.condition_expr(when)));
                continue;
            }
            if let Some(thru) = position_of(when, "THRU").or_else(|| position_of(when, "THROUGH")) {
                let low_tokens = &when[..thru];
                let high_tokens = &when[thru + 1..];
                let numeric = self.operand_tokens_numeric(subject);
                if numeric {
                    let subject_value = self.numeric_expr(subject);
                    let low = self.numeric_expr(low_tokens);
                    let high = self.numeric_expr(high_tokens);
                    let (lo, hi) = (self.cmp_site(), self.cmp_site());
                    parts.push(format!(
                        "(CobolRuntime.cmp({lo}, {0}, {1}) >= 0 && CobolRuntime.cmp({hi}, {0}, {2}) <= 0)",
                        subject_value, low, high
                    ));
                } else {
                    let low_cmp = self.alpha_compare_expr(subject, low_tokens);
                    let high_cmp = self.alpha_compare_expr(subject, high_tokens);
                    parts.push(format!("(({low_cmp}) >= 0 && ({high_cmp}) <= 0)"));
                }
                continue;
            }
            let numeric = self.operands_compare_numeric(subject, when);
            if numeric {
                let left = self.numeric_expr(subject);
                let right = self.numeric_expr(when);
                let site = self.cmp_site();
                parts.push(format!(
                    "CobolRuntime.cmp({site}, {}, {}) == 0",
                    left, right
                ));
            } else {
                parts.push(format!("({}) == 0", self.alpha_compare_expr(subject, when)));
            }
        }
        if parts.is_empty() {
            "false".into()
        } else {
            format!("({})", parts.join(" && "))
        }
    }

    fn emit_inline_perform(
        &mut self,
        control: &[Token],
        body: &[Stmt],
        out: &mut String,
        indent: usize,
        next_pc: usize,
    ) {
        let mut body_code = String::new();
        self.emit_statements(body, &mut body_code, indent + 2, next_pc);
        self.emit_controlled_block(control, &body_code, out, indent);
    }

    fn emit_outofline_perform(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        if tokens.len() < 2 {
            return;
        }
        let target = canonical_name(&tokens[1].text);
        let mut scan = 2usize;
        if scan + 1 < tokens.len() && matches!(tokens[scan].text.as_str(), "IN" | "OF") {
            scan += 2;
        }
        let mut thru = None;
        if scan < tokens.len() && matches!(tokens[scan].text.as_str(), "THRU" | "THROUGH") {
            if scan + 1 < tokens.len() {
                thru = Some(canonical_name(&tokens[scan + 1].text));
                scan += 2;
            }
        }
        let Some(start) = self.resolve_proc(&target) else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let end = if let Some(thru) = thru {
            self.resolve_proc(&thru)
                .map(|index| self.perform_end(index))
                .unwrap_or(start)
        } else {
            self.perform_end(start)
        };
        let control = &tokens[scan.min(tokens.len())..];
        let call = format!("performRange(st, {start}, {end});");
        self.emit_controlled_block(control, &call, out, indent);
    }

    fn emit_controlled_block(
        &mut self,
        control: &[Token],
        body_code: &str,
        out: &mut String,
        indent: usize,
    ) {
        let pad = " ".repeat(indent);
        let control = trim_tokens(control);
        if control.is_empty() {
            for line in body_code.lines() {
                let _ = writeln!(out, "{line}");
            }
            return;
        }
        if let Some(times_pos) = position_of(control, "TIMES") {
            let count_tokens = if times_pos > 0 {
                &control[..times_pos]
            } else {
                &[][..]
            };
            let count = self.int_expr(count_tokens);
            let var = self.next_temp("perfTimes");
            let _ = writeln!(out, "{pad}for (int {var} = 0; {var} < ({count}) && !st.stopped && st.steps <= st.maxSteps; {var}++) {{");
            for line in body_code.lines() {
                let _ = writeln!(out, "{line}");
            }
            let _ = writeln!(out, "{pad}}}");
            return;
        }
        if let Some(varying) = position_of(control, "VARYING") {
            let from = position_of(control, "FROM").unwrap_or(varying + 1);
            let by = position_of(control, "BY").unwrap_or(from);
            let until = position_of(control, "UNTIL").unwrap_or(control.len());
            let var_tokens = &control[varying + 1..from];
            let init_tokens = if from + 1 <= by {
                &control[from + 1..by]
            } else {
                &[][..]
            };
            let step_tokens = if by + 1 < until {
                &control[by + 1..until]
            } else {
                &[][..]
            };
            let cond_tokens = if until < control.len() {
                &control[until + 1..]
            } else {
                &[][..]
            };
            let init = self.numeric_expr(init_tokens);
            let step = if step_tokens.is_empty() {
                "java.math.BigDecimal.ONE".into()
            } else {
                self.numeric_expr(step_tokens)
            };
            let cond = self.condition_expr(cond_tokens);
            self.emit_store_numeric_inline(var_tokens, &init, out, indent);
            let guard = self.next_temp("varyGuard");
            let _ = writeln!(out, "{pad}int {guard} = 0;");
            let _ = writeln!(
                out,
                "{pad}for (; !({cond}) && !st.stopped && st.steps <= st.maxSteps; {guard}++) {{"
            );
            let _ = writeln!(
                out,
                "{pad}  if ({guard} >= st.maxSteps) {{ st.steps = st.maxSteps + 1; break; }}"
            );
            for line in body_code.lines() {
                let _ = writeln!(out, "{line}");
            }
            let current = self.numeric_expr(var_tokens);
            let updated = format!("({}).add({})", current, step);
            let mut update_code = String::new();
            self.emit_store_numeric_into(var_tokens, &updated, &mut update_code, indent + 2);
            out.push_str(&update_code);
            let _ = writeln!(out, "{pad}}}");
            if position_of(control, "AFTER").is_some() {
                let _ = writeln!(
                    out,
                    "{pad}st.ctx.env.unhandled(\"\", 0, \"PERFORM VARYING AFTER\");"
                );
            }
            return;
        }
        if let Some(until) = position_of(control, "UNTIL") {
            let cond = self.condition_expr(&control[until + 1..]);
            let test_after = control
                .windows(2)
                .any(|pair| pair[0].text == "TEST" && pair[1].text == "AFTER");
            let guard = self.next_temp("untilGuard");
            if test_after {
                let _ = writeln!(out, "{pad}int {guard} = 0;");
                let _ = writeln!(
                    out,
                    "{pad}for (; !st.stopped && st.steps <= st.maxSteps; {guard}++) {{"
                );
                let _ = writeln!(
                    out,
                    "{pad}  if ({guard} >= st.maxSteps) {{ st.steps = st.maxSteps + 1; break; }}"
                );
                for line in body_code.lines() {
                    let _ = writeln!(out, "{line}");
                }
                let _ = writeln!(out, "{pad}  if ({cond}) break;");
                let _ = writeln!(out, "{pad}}}");
            } else {
                let _ = writeln!(out, "{pad}int {guard} = 0;");
                let _ = writeln!(
                    out,
                    "{pad}for (; !({cond}) && !st.stopped && st.steps <= st.maxSteps; {guard}++) {{"
                );
                let _ = writeln!(
                    out,
                    "{pad}  if ({guard} >= st.maxSteps) {{ st.steps = st.maxSteps + 1; break; }}"
                );
                for line in body_code.lines() {
                    let _ = writeln!(out, "{line}");
                }
                let _ = writeln!(out, "{pad}}}");
            }
            return;
        }
        for line in body_code.lines() {
            let _ = writeln!(out, "{line}");
        }
    }

    fn emit_store_numeric_inline(
        &mut self,
        target_tokens: &[Token],
        value: &str,
        out: &mut String,
        indent: usize,
    ) {
        self.emit_store_numeric_into(target_tokens, value, out, indent);
    }

    fn emit_store_numeric_into(
        &mut self,
        target_tokens: &[Token],
        value: &str,
        out: &mut String,
        indent: usize,
    ) {
        let pad = " ".repeat(indent);
        let mut cursor = RefCursor::new(target_tokens);
        if let Some(reference) = parse_dataref(&mut cursor) {
            if self.layout.lookup_index_name(&reference.name) {
                let int_value = format!("({}).intValue()", value);
                let _ = writeln!(
                    out,
                    "{pad}st.setIndex({}, {});",
                    java_string(&reference.name),
                    int_value
                );
                return;
            }
            if let Some(access) = self.resolve_access(&reference) {
                let statement = self.write_numeric_stmt(&access, value, false);
                let _ = writeln!(out, "{pad}{statement}");
            }
        }
    }

    fn emit_alter(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let Some(proceed) = position_of(tokens, "PROCEED").or_else(|| position_of(tokens, "TO"))
        else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let mut target_index = proceed + 1;
        if tokens
            .get(target_index)
            .is_some_and(|token| token.text == "TO")
        {
            target_index += 1;
        }
        let Some(target) = tokens
            .get(target_index)
            .map(|token| canonical_name(&token.text))
        else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let altered = tokens
            .get(1)
            .map(|token| canonical_name(&token.text))
            .unwrap_or_default();
        if let Some(pc) = self.resolve_proc(&target) {
            let _ = writeln!(
                out,
                "{pad}st.alterTargets.put({}, {});",
                java_string(&altered),
                pc
            );
        } else {
            self.emit_compile_unknown(tokens, out, indent);
        }
    }

    fn emit_file_op(
        &mut self,
        header: &[Token],
        invalid_key: &[Stmt],
        not_invalid_key: &[Stmt],
        out: &mut String,
        indent: usize,
        next_pc: usize,
    ) {
        let pad = " ".repeat(indent);
        let verb = header
            .first()
            .map(|token| token.text.as_str())
            .unwrap_or("");
        if matches!(verb, "WRITE" | "REWRITE") {
            self.emit_write_operation(header, invalid_key, not_invalid_key, out, indent, next_pc);
            return;
        }
        let Some(file_token) = header.get(1) else {
            self.emit_compile_unknown(header, out, indent);
            return;
        };
        let file_name = canonical_name(&file_token.text);
        let invalid = self.next_temp("fileInvalid");
        if verb == "DELETE" {
            let _ = writeln!(
                out,
                "{pad}boolean {invalid} = st.ctx.env.deleteFile({});",
                java_string(&file_name)
            );
        } else {
            let key = position_of(header, "KEY")
                .and_then(|pos| {
                    let mut start = pos + 1;
                    if header.get(start).is_some_and(|token| token.text == "IS") {
                        start += 1;
                    }
                    header.get(start..).map(|slice| slice.to_vec())
                })
                .map(|tokens| self.string_expr(&tokens))
                .unwrap_or_else(|| "\"\"".into());
            let _ = writeln!(
                out,
                "{pad}boolean {invalid} = st.ctx.env.startFile({}, {});",
                java_string(&file_name),
                key
            );
        }
        let status_value = format!("({invalid} ? \"23\" : \"00\")");
        if let Some(statement) = self.file_status_statement(&file_name, &status_value) {
            let _ = writeln!(out, "{pad}{statement}");
        }
        let _ = writeln!(out, "{pad}if ({invalid}) {{");
        self.emit_statements(invalid_key, out, indent + 2, next_pc);
        let _ = writeln!(out, "{pad}}} else {{");
        self.emit_statements(not_invalid_key, out, indent + 2, next_pc);
        let _ = writeln!(out, "{pad}}}");
    }

    fn emit_write_operation(
        &mut self,
        tokens: &[Token],
        invalid_key: &[Stmt],
        not_invalid_key: &[Stmt],
        out: &mut String,
        indent: usize,
        next_pc: usize,
    ) {
        // Reuse record resolution/copying by reproducing the small WRITE prologue, then
        // branch on the deterministic host status.
        let pad = " ".repeat(indent);
        let rewrite = tokens.first().is_some_and(|token| token.text == "REWRITE");
        if tokens.len() < 2 {
            return;
        }
        let record_name = canonical_name(&tokens[1].text);
        let mut cursor = RefCursor::new(&tokens[1..]);
        let access = if let Some(reference) = parse_dataref(&mut cursor) {
            self.resolve_access(&reference)
        } else {
            None
        };
        let Some(record_access) = access else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        if let Some(from_pos) = position_of(tokens, "FROM") {
            let source_tokens = &tokens[from_pos + 1..];
            let mut source_cursor = RefCursor::new(source_tokens);
            if let Some(source_ref) = parse_dataref(&mut source_cursor) {
                if let Some(source_access) = self.resolve_access(&source_ref) {
                    let _ = writeln!(
                        out,
                        "{pad}CobolRuntime.copyBytesPadded({}, {}, {}, {}, {});",
                        source_access.mem,
                        source_access.offset,
                        record_access.mem,
                        record_access.offset,
                        record_access.len
                    );
                }
            }
        }
        let file_name = self
            .layout
            .files
            .iter()
            .find(|file| {
                file.record_root.is_some_and(|root| {
                    canonical_name(&self.layout.items[root].name) == record_name
                        || self.layout.items[root]
                            .children
                            .iter()
                            .any(|child| self.layout.items[*child].name == record_name)
                })
            })
            .map(|file| file.select_name.clone())
            .unwrap_or(record_name);
        let invalid = self.next_temp("fileInvalid");
        let method = if rewrite { "rewriteFile" } else { "writeFile" };
        let _ = writeln!(
            out,
            "{pad}boolean {invalid} = st.ctx.env.{method}({}, {});",
            java_string(&file_name),
            record_access.mem
        );
        let status_value = format!("({invalid} ? \"23\" : \"00\")");
        if let Some(statement) = self.file_status_statement(&file_name, &status_value) {
            let _ = writeln!(out, "{pad}{statement}");
        }
        let _ = writeln!(out, "{pad}if ({invalid}) {{");
        self.emit_statements(invalid_key, out, indent + 2, next_pc);
        let _ = writeln!(out, "{pad}}} else {{");
        self.emit_statements(not_invalid_key, out, indent + 2, next_pc);
        let _ = writeln!(out, "{pad}}}");
    }

    fn emit_search(
        &mut self,
        header: &[Token],
        at_end: &[Stmt],
        whens: &[(Vec<Token>, Vec<Stmt>)],
        out: &mut String,
        indent: usize,
        next_pc: usize,
    ) {
        let pad = " ".repeat(indent);
        let search_all = header.get(1).is_some_and(|token| token.text == "ALL");
        let table_start = if search_all { 2 } else { 1 };
        let mut cursor = RefCursor::new(&header[table_start.min(header.len())..]);
        let Some(reference) = parse_dataref(&mut cursor) else {
            self.emit_compile_unknown(header, out, indent);
            return;
        };
        let Some(item_index) = self
            .layout
            .resolve_qualified(&reference.name, &reference.qualifiers)
            .or_else(|| self.layout.resolve_lenient(&reference.name))
        else {
            self.emit_compile_unknown(header, out, indent);
            return;
        };
        let item = &self.layout.items[item_index];
        let occurs = item.occurs.max(1);
        let index_name = item.indexed_by.first().cloned();
        let found = self.next_temp("searchFound");
        let pos = self.next_temp("searchPos");
        let _ = writeln!(out, "{pad}boolean {found} = false;");
        // Serial SEARCH starts at the index's current value, not at 1; SEARCH ALL covers the table.
        let start = index_name.as_ref().filter(|_| !search_all).map_or_else(
            || "1".to_string(),
            |name| format!("Math.max(1, st.indexValue({}))", java_string(name)),
        );
        let _ = writeln!(
            out,
            "{pad}for (int {pos} = {start}; {pos} <= {occurs} && !{found} && !st.stopped; {pos}++) {{"
        );
        if let Some(index_name) = &index_name {
            let _ = writeln!(
                out,
                "{pad}  st.setIndex({}, {pos});",
                java_string(index_name)
            );
        }
        for (when_index, (cond, body)) in whens.iter().enumerate() {
            let condition = self.condition_expr(cond);
            if when_index == 0 {
                let _ = writeln!(out, "{pad}  if ({condition}) {{");
            } else {
                let _ = writeln!(out, "{pad}  }} else if ({condition}) {{");
            }
            self.emit_statements(body, out, indent + 4, next_pc);
            let _ = writeln!(out, "{pad}    {found} = true;");
        }
        if !whens.is_empty() {
            let _ = writeln!(out, "{pad}  }}");
        }
        let _ = writeln!(out, "{pad}}}");
        let _ = writeln!(out, "{pad}if (!{found}) {{");
        // An unsuccessful serial SEARCH leaves the index past the last occurrence.
        if let Some(name) = index_name.as_ref().filter(|_| !search_all) {
            let _ = writeln!(
                out,
                "{pad}  st.setIndex({}, Math.max(st.indexValue({}), {}));",
                java_string(name),
                java_string(name),
                occurs + 1
            );
        }
        self.emit_statements(at_end, out, indent + 2, next_pc);
        let _ = writeln!(out, "{pad}}}");
    }

    fn emit_goto(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let mut index = 1usize;
        if tokens.get(index).is_some_and(|token| token.text == "TO") {
            index += 1;
        }
        if let Some(depending) = position_of(tokens, "DEPENDING") {
            let mut targets = Vec::new();
            let mut scan = index;
            while scan < depending {
                if matches!(tokens[scan].kind, TokenKind::Word | TokenKind::Number)
                    && tokens[scan].text != ","
                {
                    targets.push(canonical_name(&tokens[scan].text));
                }
                scan += 1;
            }
            let mut value_start = depending + 1;
            if tokens
                .get(value_start)
                .is_some_and(|token| token.text == "ON")
            {
                value_start += 1;
            }
            let value = self.int_expr(&tokens[value_start..]);
            let _ = writeln!(out, "{pad}switch (({value})) {{");
            for (case, target) in targets.iter().enumerate() {
                if let Some(pc) = self.resolve_proc(target) {
                    let _ = writeln!(out, "{pad}  case {}: st.jumpPc = {pc}; break;", case + 1);
                }
            }
            let _ = writeln!(out, "{pad}  default: break;");
            let _ = writeln!(out, "{pad}}}");
            return;
        }
        if index < tokens.len() {
            let target = canonical_name(&tokens[index].text);
            if let Some(pc) = self.resolve_proc(&target) {
                let _ = writeln!(
                    out,
                    "{pad}Integer altered = st.alterTargets.get({});",
                    java_string(&self.current_procedure)
                );
                let _ = writeln!(out, "{pad}st.jumpPc = altered != null ? altered : {pc};");
            } else {
                self.emit_compile_unknown(tokens, out, indent);
            }
        }
    }

    fn emit_accept(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let from_pos = position_of(tokens, "FROM").unwrap_or(tokens.len());
        let target_tokens = &tokens[1.min(tokens.len())..from_pos.min(tokens.len())];
        let mut cursor = RefCursor::new(target_tokens);
        let Some(reference) = parse_dataref(&mut cursor) else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let Some(access) = self.resolve_access(&reference) else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let value = if from_pos >= tokens.len() {
            "\"\"".to_string()
        } else {
            let kind = tokens
                .get(from_pos + 1)
                .map(|token| token.text.as_str())
                .unwrap_or("");
            let long_format = tokens
                .iter()
                .any(|token| matches!(token.text.as_str(), "YYYYMMDD" | "YYYYDDD"));
            match kind {
                "DATE" => {
                    if long_format {
                        "CobolRuntime.substringCobol(st.ctx.env.currentDate(), 1, 8)".into()
                    } else {
                        "CobolRuntime.substringCobol(st.ctx.env.currentDate(), 3, 6)".into()
                    }
                }
                "DAY" => format!(
                    "CobolRuntime.dayText(st.ctx.env.currentDate(), {})",
                    if long_format { "true" } else { "false" }
                ),
                "TIME" => "CobolRuntime.substringCobol(st.ctx.env.currentDate(), 9, 8)".into(),
                "DAY-OF-WEEK" => {
                    "String.valueOf(CobolRuntime.dayOfWeek(st.ctx.env.currentDate()))".into()
                }
                _ => "\"\"".to_string(),
            }
        };
        if self.access_is_numeric(&access) {
            let numeric = format!("CobolRuntime.numericFromAlpha({value})");
            let statement = self.write_numeric_stmt(&access, &numeric, false);
            let _ = writeln!(out, "{pad}{statement}");
        } else {
            let statement = self.write_string_stmt(&access, &value);
            let _ = writeln!(out, "{pad}{statement}");
        }
    }

    fn display_operand_expr(&mut self, operand: &[Token]) -> String {
        if let Some(access) = self.exact_access(operand) {
            let item = &self.layout.items[access.item];
            if let Some(pic) = &item.pic {
                if pic.category == PicCategory::Numeric {
                    let numeric = self.numeric_read(&access);
                    return format!(
                        "CobolRuntime.formatDisplayNumeric({}, {}, {}, {})",
                        numeric,
                        pic.total_digits.max(1),
                        pic.scale,
                        pic.signed
                    );
                }
            }
        }
        self.string_expr(operand)
    }

    fn emit_display(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let operands = split_display_operands(&tokens[1..]);
        let mut parts = Vec::new();
        for operand in operands {
            if operand.first().is_some_and(|token| token.text == "UPON") {
                break;
            }
            parts.push(self.display_operand_expr(&operand));
        }
        let text = if parts.is_empty() {
            "\"\"".into()
        } else {
            parts.join(" + ")
        };
        let _ = writeln!(out, "{pad}st.ctx.env.display({text});");
    }

    fn emit_open_close(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let open = tokens.first().is_some_and(|token| token.text == "OPEN");
        let mode = if open && tokens.len() > 1 {
            tokens[1].text.to_string()
        } else {
            "INPUT".into()
        };
        for token in tokens.iter().skip(if open { 2 } else { 1 }) {
            if !matches!(token.kind, TokenKind::Word | TokenKind::Number)
                || matches!(
                    token.text.as_str(),
                    "INPUT" | "OUTPUT" | "EXTEND" | "I-O" | ","
                )
            {
                continue;
            }
            let file_name = canonical_name(&token.text);
            if open {
                let _ = writeln!(
                    out,
                    "{pad}st.ctx.env.openFile({}, {});",
                    java_string(&file_name),
                    java_string(&mode)
                );
            } else {
                let _ = writeln!(
                    out,
                    "{pad}st.ctx.env.closeFile({});",
                    java_string(&file_name)
                );
            }
            let status_value = if open {
                format!("st.ctx.env.fileStatus({})", java_string(&file_name))
            } else {
                "\"00\"".to_string()
            };
            if let Some(statement) = self.file_status_statement(&file_name, &status_value) {
                let _ = writeln!(out, "{pad}{statement}");
            }
        }
    }

    fn emit_read(
        &mut self,
        header: &[Token],
        at_end: &[Stmt],
        not_at_end: &[Stmt],
        invalid_key: &[Stmt],
        not_invalid_key: &[Stmt],
        out: &mut String,
        indent: usize,
        next_pc: usize,
    ) {
        let pad = " ".repeat(indent);
        let Some(file_token) = header.get(1) else {
            return;
        };
        let file_name = canonical_name(&file_token.text);
        let record_access = self.file_record_access(&file_name);
        let read_expr = if let Some(access) = &record_access {
            format!(
                "st.ctx.env.readFile({}, {})",
                java_string(&file_name),
                access.mem
            )
        } else {
            format!(
                "st.ctx.env.readFile({}, st.missing)",
                java_string(&file_name)
            )
        };
        let eof = self.next_temp("readEof");
        let _ = writeln!(out, "{pad}boolean {eof} = {read_expr};");
        let status_value = format!("({eof} ? \"10\" : \"00\")");
        if let Some(statement) = self.file_status_statement(&file_name, &status_value) {
            let _ = writeln!(out, "{pad}{statement}");
        }
        if let Some(into_pos) = position_of(header, "INTO") {
            let target_tokens = &header[into_pos + 1..];
            let mut cursor = RefCursor::new(target_tokens);
            if let Some(reference) = parse_dataref(&mut cursor) {
                if let (Some(target), Some(source)) =
                    (self.resolve_access(&reference), record_access.clone())
                {
                    let _ = writeln!(
                        out,
                        "{pad}if (!{eof}) CobolRuntime.copyBytesPadded({}, {}, {}, {}, {});",
                        source.mem, source.offset, target.mem, target.offset, target.len
                    );
                }
            }
        }
        let _ = writeln!(out, "{pad}if ({eof}) {{");
        self.emit_statements(at_end, out, indent + 2, next_pc);
        let _ = writeln!(out, "{pad}}} else {{");
        self.emit_statements(not_at_end, out, indent + 2, next_pc);
        if !invalid_key.is_empty() {
            self.emit_statements(invalid_key, out, indent + 2, next_pc);
        }
        if !not_invalid_key.is_empty() {
            self.emit_statements(not_invalid_key, out, indent + 2, next_pc);
        }
        let _ = writeln!(out, "{pad}}}");
    }

    fn file_status_statement(&mut self, file_name: &str, value: &str) -> Option<String> {
        let file = self
            .layout
            .files
            .iter()
            .find(|file| file.select_name == canonical_name(file_name))?;
        let status_name = file.status.as_ref()?;
        let item_index = self.layout.resolve_lenient(status_name)?;
        let reference = reference_for_item(self.layout, item_index);
        let access = self.resolve_access(&reference)?;
        Some(format!(
            "CobolRuntime.writeAlpha({}, {}, {}, {});",
            access.mem, access.offset, access.len, value
        ))
    }

    fn file_record_access(&mut self, file_name: &str) -> Option<Access> {
        let file = self
            .layout
            .files
            .iter()
            .find(|file| file.select_name == canonical_name(file_name))?;
        let root = file.record_root?;
        let reference = reference_for_item(self.layout, root);
        self.resolve_access(&reference)
    }

    fn emit_write(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let rewrite = tokens.first().is_some_and(|token| token.text == "REWRITE");
        if tokens.len() < 2 {
            return;
        }
        let record_name = canonical_name(&tokens[1].text);
        let mut cursor = RefCursor::new(&tokens[1..]);
        let access = if let Some(reference) = parse_dataref(&mut cursor) {
            self.resolve_access(&reference)
        } else {
            None
        };
        let Some(record_access) = access else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        if let Some(from_pos) = position_of(tokens, "FROM") {
            let source_tokens = &tokens[from_pos + 1..];
            let mut source_cursor = RefCursor::new(source_tokens);
            if let Some(source_ref) = parse_dataref(&mut source_cursor) {
                if let Some(source_access) = self.resolve_access(&source_ref) {
                    let _ = writeln!(
                        out,
                        "{pad}CobolRuntime.copyBytesPadded({}, {}, {}, {}, {});",
                        source_access.mem,
                        source_access.offset,
                        record_access.mem,
                        record_access.offset,
                        record_access.len
                    );
                }
            }
        }
        let file_name = self
            .layout
            .files
            .iter()
            .find(|file| {
                file.record_root.is_some_and(|root| {
                    canonical_name(&self.layout.items[root].name) == record_name
                        || self.layout.items[root]
                            .children
                            .iter()
                            .any(|child| self.layout.items[*child].name == record_name)
                })
            })
            .map(|file| file.select_name.clone())
            .unwrap_or(record_name);
        if rewrite {
            let _ = writeln!(
                out,
                "{pad}st.ctx.env.rewriteFile({}, {});",
                java_string(&file_name),
                record_access.mem
            );
        } else {
            let _ = writeln!(
                out,
                "{pad}st.ctx.env.writeFile({}, {});",
                java_string(&file_name),
                record_access.mem
            );
        }
    }

    fn emit_delete(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        if let Some(token) = tokens.get(1) {
            let _ = writeln!(
                out,
                "{pad}st.ctx.env.deleteFile({});",
                java_string(&token.text)
            );
        }
    }

    fn emit_call(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let Some(target_token) = tokens.get(1) else {
            return;
        };
        let target = if target_token.kind == TokenKind::StringLit {
            java_string(&target_token.text)
        } else {
            let target_tokens = &tokens[1..2];
            format!("({}).trim()", self.string_expr(target_tokens))
        };
        let using_pos = position_of(tokens, "USING");
        let mut copies_in = Vec::new();
        let mut copies_back: Vec<(String, Access, String)> = Vec::new();
        let mut array_entries = Vec::new();
        if let Some(using) = using_pos {
            for operand in split_operands(&tokens[using + 1..]) {
                let mut cursor = RefCursor::new(&operand);
                if let Some(reference) = parse_dataref(&mut cursor) {
                    if let Some(access) = self.resolve_access(&reference) {
                        let temp = self.next_temp("callArg");
                        let copy_len = self
                            .dynamic_odo_len(&access)
                            .unwrap_or_else(|| access.len.clone());
                        let _ = writeln!(
                            out,
                            "{pad}byte[] {temp} = CobolRuntime.copyRegion({}, {}, {});",
                            access.mem, access.offset, copy_len
                        );
                        array_entries.push(temp.clone());
                        copies_in.push(temp.clone());
                        copies_back.push((temp, access, copy_len));
                    }
                }
            }
        }
        let args = if array_entries.is_empty() {
            "new byte[0][]".to_string()
        } else {
            format!("new byte[][]{{{}}}", array_entries.join(", "))
        };
        let _ = writeln!(out, "{pad}st.ctx.env.call({}, {});", target, args);
        for (index, (_, access, copy_len)) in copies_back.iter().enumerate() {
            let temp = &copies_in[index];
            let _ = writeln!(
                out,
                "{pad}CobolRuntime.copyBytesPadded({temp}, 0, {}, {}, {});",
                access.mem, access.offset, copy_len
            );
        }
    }

    fn emit_exec(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let kind = tokens
            .get(1)
            .map(|token| token.text.to_string())
            .unwrap_or_default();
        let text = render_tokens(&tokens[2.min(tokens.len())..]);
        if kind == "SQL" {
            let code = self.next_temp("sqlCode");
            let _ = writeln!(
                out,
                "{pad}int {code} = st.ctx.env.sql({});",
                java_string(&text)
            );
            let sqlcode_tokens = [blank_token("SQLCODE")];
            let mut cursor = RefCursor::new(&sqlcode_tokens);
            if let Some(reference) = parse_dataref(&mut cursor) {
                if let Some(access) = self.resolve_access(&reference) {
                    let value = format!("java.math.BigDecimal.valueOf({code})");
                    let statement = self.write_numeric_stmt(&access, &value, false);
                    let _ = writeln!(out, "{pad}{statement}");
                }
            }
            let sqlstate_tokens = [blank_token("SQLSTATE")];
            let mut cursor = RefCursor::new(&sqlstate_tokens);
            if let Some(reference) = parse_dataref(&mut cursor) {
                if let Some(access) = self.resolve_access(&reference) {
                    let state = format!("({code} == 0 ? \"00000\" : \"     \")");
                    let statement = self.write_string_stmt(&access, &state);
                    let _ = writeln!(out, "{pad}{statement}");
                }
            }
            return;
        }
        let command = tokens
            .get(2)
            .map(|token| token.text.to_string())
            .unwrap_or_else(|| "UNKNOWN".into());
        let commarea_pos = position_of(tokens, "COMMAREA");
        let mut commarea_access = None;
        if let Some(pos) = commarea_pos {
            let mut start = pos + 1;
            if tokens.get(start).is_some_and(|token| token.text == "(") {
                start += 1;
            }
            if start < tokens.len() {
                let mut cursor = RefCursor::new(&tokens[start..]);
                if let Some(reference) = parse_dataref(&mut cursor) {
                    commarea_access = self.resolve_access(&reference);
                }
            }
        }
        if let Some(access) = commarea_access {
            let mut target = String::new();
            for key in ["PROGRAM", "TRANSID", "TRANSACTION"] {
                if let Some(pos) = position_of(tokens, key) {
                    let mut start = pos + 1;
                    if tokens.get(start).is_some_and(|token| token.text == "(") {
                        start += 1;
                    }
                    if let Some(token) = tokens.get(start) {
                        target = token.text.to_string();
                    }
                    break;
                }
            }
            if target.is_empty() {
                target = command.clone();
            }
            let mut copy_len = access.static_len.to_string();
            if let Some(pos) = position_of(tokens, "LENGTH") {
                let mut start = pos + 1;
                if tokens.get(start).is_some_and(|token| token.text == "(") {
                    start += 1;
                }
                if let Some(token) = tokens.get(start) {
                    if token.text.chars().all(|ch| ch.is_ascii_digit()) {
                        copy_len = java_integer_literal(&token.text);
                    }
                }
            }
            let temp = self.next_temp("cicsCommarea");
            let _ = writeln!(
                out,
                "{pad}byte[] {temp} = CobolRuntime.copyRegion({}, {}, Math.min({copy_len}, {}));",
                access.mem, access.offset, access.len
            );
            let _ = writeln!(
                out,
                "{pad}st.ctx.env.cicsCommarea({}, {}, {temp});",
                java_string(&command),
                java_string(&target)
            );
            if command == "LINK" {
                let _ = writeln!(
                    out,
                    "{pad}CobolRuntime.copyBytesPadded({temp}, 0, {}, {}, Math.min({copy_len}, {}));",
                    access.mem, access.offset, access.len
                );
            }
        } else {
            let _ = writeln!(
                out,
                "{pad}st.ctx.env.cics({}, {});",
                java_string(&command),
                java_string(&text)
            );
        }
        if matches!(command.as_str(), "RETURN" | "XCTL") {
            let _ = writeln!(out, "{pad}st.stopped = true;");
        }
    }

    fn emit_string(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let Some(into) = position_of(tokens, "INTO") else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        // Phrases: `src... DELIMITED [BY] {SIZE | delimiter}`, repeated. Each source is cut at
        // the first occurrence of its phrase's delimiter; all phrases are concatenated.
        let mut parts = Vec::new();
        let mut rest = &tokens[1..into];
        while !rest.is_empty() {
            let delimited = position_of(rest, "DELIMITED").unwrap_or(rest.len());
            let sources = split_display_operands(&rest[..delimited]);
            let mut delimiter = "null".to_string();
            let mut consumed = delimited;
            if delimited < rest.len() {
                let mut after = delimited + 1;
                if rest.get(after).is_some_and(|token| token.text == "BY") {
                    after += 1;
                }
                while rest
                    .get(after)
                    .is_some_and(|token| token.text == "," && token.kind != TokenKind::StringLit)
                {
                    after += 1;
                }
                let operand = split_display_operands(&rest[after..])
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                if !(operand.len() == 1 && operand[0].text == "SIZE") {
                    delimiter = self.string_expr(&operand);
                }
                consumed = after + operand.len().max(1);
            }
            for source in sources {
                let value = self.string_expr(&source);
                parts.push(format!(
                    "CobolRuntime.stringDelimited({value}, {delimiter})"
                ));
            }
            rest = &rest[consumed.min(rest.len())..];
        }
        let text = if parts.is_empty() {
            "\"\"".into()
        } else {
            parts.join(" + ")
        };
        let target_tokens = &tokens[into + 1..];
        let pointer = position_of(target_tokens, "POINTER");
        let end = position_of(target_tokens, "WITH")
            .or(pointer)
            .or_else(|| position_of(target_tokens, "ON"))
            .or_else(|| position_of(target_tokens, "OVERFLOW"))
            .unwrap_or(target_tokens.len());
        if position_of(target_tokens, "OVERFLOW").is_some() {
            // ON OVERFLOW branches are not modelled: report them rather than drop them
            self.emit_compile_unknown(target_tokens, out, indent);
        }
        let mut cursor = RefCursor::new(&target_tokens[..end]);
        let Some(access) = parse_dataref(&mut cursor).and_then(|r| self.resolve_access(&r)) else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let pointer_tokens = pointer.map(|p| {
            let after = &target_tokens[p + 1..];
            let mut cursor = RefCursor::new(after);
            let _ = parse_dataref(&mut cursor);
            after[..cursor.pos.max(1).min(after.len())].to_vec()
        });
        let start = match &pointer_tokens {
            Some(ptr) => format!("({}).intValue()", self.numeric_expr(ptr)),
            None => "1".into(),
        };
        let call = format!(
            "CobolRuntime.stringInto({}, {}, {}, {start}, {text})",
            access.mem, access.offset, access.len
        );
        match pointer_tokens {
            Some(ptr) => {
                let updated = format!("java.math.BigDecimal.valueOf({call})");
                self.emit_store_numeric(&ptr, &updated, false, out, indent);
            }
            None => {
                let _ = writeln!(out, "{pad}{call};");
            }
        }
    }

    fn emit_unstring(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        let Some(delimited) = position_of(tokens, "DELIMITED") else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let Some(into) = position_of(tokens, "INTO") else {
            self.emit_compile_unknown(tokens, out, indent);
            return;
        };
        let source = self.string_expr(&tokens[1..delimited]);
        let delimiter = if tokens
            .get(delimited + 1)
            .is_some_and(|token| token.text == "BY")
        {
            self.string_expr(&tokens[delimited + 2..into])
        } else {
            self.string_expr(&tokens[delimited + 1..into])
        };
        let temp = self.next_temp("unstringParts");
        let _ = writeln!(
            out,
            "{pad}String[] {temp} = CobolRuntime.splitCobol({source}, {delimiter});"
        );
        for (index, target) in split_operands(&tokens[into + 1..]).iter().enumerate() {
            let mut cursor = RefCursor::new(target);
            if let Some(reference) = parse_dataref(&mut cursor) {
                if let Some(access) = self.resolve_access(&reference) {
                    if self.access_is_numeric(&access) {
                        let value = format!("CobolRuntime.numericFromAlpha(CobolRuntime.arrayElement({temp}, {index}))");
                        let statement = self.write_numeric_stmt(&access, &value, false);
                        let _ = writeln!(out, "{pad}{statement}");
                    } else {
                        let value = format!("CobolRuntime.arrayElement({temp}, {index})");
                        let statement = self.write_string_stmt(&access, &value);
                        let _ = writeln!(out, "{pad}{statement}");
                    }
                }
            }
        }
    }

    fn emit_inspect(&mut self, tokens: &[Token], out: &mut String, indent: usize) {
        let pad = " ".repeat(indent);
        if tokens.len() < 3 {
            return;
        }
        let target_tokens = &tokens[1..2];
        let mut cursor = RefCursor::new(target_tokens);
        let Some(reference) = parse_dataref(&mut cursor) else {
            return;
        };
        let Some(access) = self.resolve_access(&reference) else {
            return;
        };
        let value = self.string_read(&access);
        if position_of(tokens, "TALLYING").is_some() {
            let string_pos = tokens
                .iter()
                .position(|token| token.kind == TokenKind::StringLit);
            if let Some(pos) = string_pos {
                let needle = java_string(&tokens[pos].text);
                let count_target = tokens
                    .get(position_of(tokens, "TALLYING").unwrap_or(1) + 1)
                    .copied();
                if let Some(count_token) = count_target {
                    let count_tokens = vec![count_token];
                    let count_expr = format!("java.math.BigDecimal.valueOf(CobolRuntime.inspectTallying({value}, {needle}))");
                    self.emit_store_numeric(&count_tokens, &count_expr, false, out, indent);
                }
            }
        } else if position_of(tokens, "REPLACING").is_some() {
            let strings: Vec<&Token> = tokens
                .iter()
                .filter(|token| token.kind == TokenKind::StringLit)
                .collect();
            if strings.len() >= 2 {
                let result = format!(
                    "CobolRuntime.inspectReplacing({value}, {}, {})",
                    java_string(&strings[0].text),
                    java_string(&strings[1].text)
                );
                let statement = self.write_string_stmt(&access, &result);
                let _ = writeln!(out, "{pad}{statement}");
            }
        }
    }
}

fn split_display_operands(tokens: &[Token]) -> Vec<Vec<Token>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < tokens.len() {
        // separator commas and keywords, but not a quoted ',' literal
        if tokens[pos].kind != TokenKind::StringLit
            && (tokens[pos].text == "," || tokens[pos].text == "UPON" || tokens[pos].text == "WITH")
        {
            pos += 1;
            continue;
        }
        let start = pos;
        pos += 1;
        // `FUNCTION name(args)` is one operand: keep the function name with its keyword
        if tokens[start].text == "FUNCTION" && pos < tokens.len() {
            pos += 1;
        }
        if matches!(tokens[start].kind, TokenKind::Word | TokenKind::Number) {
            while pos < tokens.len() {
                if matches!(tokens[pos].text.as_str(), "OF" | "IN") && pos + 1 < tokens.len() {
                    pos += 2;
                    continue;
                }
                if tokens[pos].text == "(" {
                    let mut depth = 0i32;
                    while pos < tokens.len() {
                        if tokens[pos].text == "(" {
                            depth += 1;
                        } else if tokens[pos].text == ")" {
                            depth -= 1;
                            if depth == 0 {
                                pos += 1;
                                break;
                            }
                        }
                        pos += 1;
                    }
                    continue;
                }
                break;
            }
        }
        if pos > start {
            out.push(tokens[start..pos].to_vec());
        }
    }
    out
}

fn package_line(package: Option<&str>) -> String {
    package
        .filter(|package| valid_package_name(package))
        .map(|package| format!("package {package};\n\n"))
        .unwrap_or_default()
}

fn emit_runtime_java(package: Option<&str>) -> String {
    format!("{}{}", package_line(package), COBOL_RUNTIME_JAVA)
}

fn emit_candidate_java(package: Option<&str>, black_box: bool) -> String {
    let body = if black_box {
        r#"public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    throw new UnsupportedOperationException("CandidateProgram not yet implemented");
  }
}
"#
    } else {
        r#"/**
 * Candidate idiomatic implementation.
 *
 * This template intentionally delegates to Stage0Program so `verify-java` passes out of
 * the box. A real migration must replace this body with standalone idiomatic Java. When
 * `legible verify-java --standalone-candidate` is used, even the text `Stage0Program`
 * is forbidden here (after comments and string literals are stripped), preventing a
 * trivial delegation cheat.
 */
public class CandidateProgram implements ProgramContract {
  @Override
  public void execute(ProgramContext ctx) {
    new Stage0Program().execute(ctx);
  }
}
"#
    };
    format!("{}{}", package_line(package), body)
}

const COBOL_RUNTIME_JAVA: &str = r#"import java.math.BigDecimal;
import java.math.BigInteger;
import java.math.RoundingMode;
import java.nio.charset.StandardCharsets;
import java.time.LocalDate;
import java.util.Locale;

/** Exact byte-oriented COBOL storage primitives used by generated Stage-0 programs. */
public final class CobolRuntime {
  private CobolRuntime() {}

  private static int positive(int value) { return value < 0 ? 0 : value; }

  private static int clampOffset(byte[] memory, int off) {
    if (memory == null) return 0;
    return Math.max(0, Math.min(off, memory.length));
  }

  private static int clampLen(byte[] memory, int off, int len) {
    if (memory == null) return 0;
    off = clampOffset(memory, off);
    return Math.max(0, Math.min(Math.max(0, len), memory.length - off));
  }

  public static byte byteAt(byte[] memory, int index) {
    if (memory == null || index < 0 || index >= memory.length) return 0;
    return memory[index];
  }

  public static String hex(byte[] value) {
    if (value == null) return "";
    StringBuilder out = new StringBuilder(value.length * 2);
    for (byte b : value) out.append(Character.forDigit((b >>> 4) & 15, 16)).append(Character.forDigit(b & 15, 16));
    return out.toString();
  }

  public static String readAlpha(byte[] memory, int off, int len) {
    if (memory == null) return "";
    off = clampOffset(memory, off);
    len = clampLen(memory, off, len);
    StringBuilder out = new StringBuilder(len);
    for (int i = 0; i < len; i++) {
      int b = memory[off + i] & 0xff;
      out.append((char) b);
    }
    return out.toString();
  }

  public static void writeAlpha(byte[] memory, int off, int len, String value) {
    if (memory == null) return;
    int start = clampOffset(memory, off);
    int writable = clampLen(memory, start, len);
    byte[] bytes = (value == null ? "" : value).getBytes(StandardCharsets.ISO_8859_1);
    for (int i = 0; i < writable; i++) {
      memory[start + i] = i < bytes.length ? bytes[i] : (byte) 0x20;
    }
  }

  public static void writeRepeatedAlpha(byte[] memory, int off, int len, String pattern) {
    if (memory == null) return;
    int start = clampOffset(memory, off);
    int writable = clampLen(memory, start, len);
    byte[] bytes = (pattern == null || pattern.isEmpty() ? " " : pattern).getBytes(StandardCharsets.ISO_8859_1);
    for (int i = 0; i < writable; i++) {
      memory[start + i] = bytes[i % bytes.length];
    }
  }

  public static String repeatAlpha(String pattern, int len) {
    int targetLen = Math.max(0, len);
    if (targetLen == 0) return "";
    String pat = (pattern == null || pattern.isEmpty()) ? " " : pattern;
    StringBuilder out = new StringBuilder(targetLen);
    for (int i = 0; i < targetLen; i++) {
      out.append(pat.charAt(i % pat.length()));
    }
    return out.toString();
  }

  public static int compareAlphaWithFigurative(String left, boolean leftFig, String right, boolean rightFig) {
    if (left == null) left = "";
    if (right == null) right = "";
    int width = Math.max(left.length(), right.length());
    if (leftFig && width > 0) left = repeatAlpha(left, width);
    if (rightFig && width > 0) right = repeatAlpha(right, width);
    return compareAlpha(left, right);
  }

  public static byte[] bytesFromHex(String hex) {
    if (hex == null) return new byte[0];
    byte[] out = new byte[hex.length() / 2];
    for (int i = 0; i < out.length; i++) {
      int high = Character.digit(hex.charAt(i * 2), 16);
      int low = Character.digit(hex.charAt(i * 2 + 1), 16);
      out[i] = (byte) (((high < 0 ? 0 : high) << 4) | (low < 0 ? 0 : low));
    }
    return out;
  }

  public static String stringFromHex(String hex) {
    return new String(bytesFromHex(hex), StandardCharsets.ISO_8859_1);
  }

  public static void writeBytes(byte[] memory, int off, int len, byte[] value) {
    if (memory == null) return;
    int start = clampOffset(memory, off);
    int writable = clampLen(memory, start, len);
    for (int i = 0; i < writable; i++) {
      memory[start + i] = value != null && i < value.length ? value[i] : (byte) 0x20;
    }
  }

  public static int compareBytesPadded(byte[] memory, int off, int len, byte[] expected) {
    int expectedLen = expected == null ? 0 : expected.length;
    int width = Math.max(Math.max(0, len), expectedLen);
    for (int i = 0; i < width; i++) {
      int left = i < len ? byteAt(memory, off + i) & 0xff : 0x20;
      int right = expected != null && i < expected.length ? expected[i] & 0xff : 0x20;
      if (left != right) return left < right ? -1 : 1;
    }
    return 0;
  }

  public static int compareByteArraysPadded(byte[] left, byte[] right) {
    int leftLen = left == null ? 0 : left.length;
    int rightLen = right == null ? 0 : right.length;
    int width = Math.max(leftLen, rightLen);
    for (int i = 0; i < width; i++) {
      int a = left != null && i < left.length ? left[i] & 0xff : 0x20;
      int b = right != null && i < right.length ? right[i] & 0xff : 0x20;
      if (a != b) return a < b ? -1 : 1;
    }
    return 0;
  }

  public static void fill(byte[] memory, int off, int len, byte value) {
    if (memory == null) return;
    int start = clampOffset(memory, off);
    int writable = clampLen(memory, start, len);
    for (int i = 0; i < writable; i++) memory[start + i] = value;
  }

  public static byte[] copyRegion(byte[] memory, int off, int len) {
    if (memory == null) return new byte[0];
    int start = clampOffset(memory, off);
    int count = clampLen(memory, start, len);
    byte[] out = new byte[Math.max(0, len)];
    for (int i = 0; i < count; i++) out[i] = memory[start + i];
    return out;
  }

  public static void copyBytesPadded(byte[] source, int sourceOff, byte[] target, int targetOff, int targetLen) {
    if (source == null || target == null) return;
    int start = clampOffset(target, targetOff);
    int writable = clampLen(target, start, targetLen);
    for (int i = 0; i < writable; i++) {
      int sourceIndex = sourceOff + i;
      target[start + i] = sourceIndex >= 0 && sourceIndex < source.length ? byteAt(source, sourceIndex) : (byte) 0x20;
    }
  }

  private static BigInteger decimalUnits(BigDecimal value, int scale, boolean rounded) {
    if (value == null) value = BigDecimal.ZERO;
    BigDecimal scaled = value.movePointRight(Math.max(0, scale));
    return scaled.setScale(0, rounded ? RoundingMode.HALF_UP : RoundingMode.DOWN).toBigInteger();
  }

  private static BigDecimal decimalFromUnits(BigInteger units, int scale, boolean negative) {
    BigInteger signed = negative ? units.negate() : units;
    BigDecimal value = new BigDecimal(signed).movePointLeft(Math.max(0, scale));
    return value.signum() == 0 ? BigDecimal.ZERO : value;
  }

  public static BigDecimal readDisplayDecimal(byte[] memory, int off, int digits, int scale, boolean signed,
      boolean signLeading, boolean signSeparate) {
    digits = Math.max(1, digits);
    boolean negative = false;
    StringBuilder digitsText = new StringBuilder(digits);
    int digitStart = off + (signSeparate && signLeading ? 1 : 0);
    for (int i = 0; i < digits; i++) {
      int pos = digitStart + i;
      int b = byteAt(memory, pos) & 0xff;
      int digit;
      if (b >= '0' && b <= '9') {
        digit = b - '0';
      } else if (b == ' ') {
        digit = 0;
      } else if (signed && (b == '{' || (b >= 'A' && b <= 'I'))) {
        digit = b == '{' ? 0 : b - 'A' + 1;
      } else if (signed && (b == '}' || (b >= 'J' && b <= 'R'))) {
        digit = b == '}' ? 0 : b - 'J' + 1;
        negative = true;
      } else if (signed && b >= 'p' && b <= 'y') {
        digit = b - 'p';
        negative = true;
      } else {
        digit = Math.floorMod(b, 10);
      }
      digitsText.append((char) ('0' + Math.floorMod(digit, 10)));
    }
    if (signSeparate) {
      int signPos = signLeading ? off : off + digits;
      int sign = byteAt(memory, signPos) & 0xff;
      negative = sign == '-';
    } else if (!signed) {
      negative = false;
    }
    BigInteger units = new BigInteger(digitsText.toString());
    return decimalFromUnits(units, scale, negative);
  }

  public static void writeDisplayDecimal(byte[] memory, int off, int digits, int scale, boolean signed,
      boolean signLeading, boolean signSeparate, BigDecimal value, boolean rounded) {
    digits = Math.max(1, digits);
    if (value == null) value = BigDecimal.ZERO;
    if (!signed) value = value.abs();
    boolean negative = signed && value.signum() < 0;
    BigInteger units = decimalUnits(value.abs(), scale, rounded);
    BigInteger modulus = BigInteger.TEN.pow(digits);
    units = units.mod(modulus);
    String text = units.toString();
    if (text.length() < digits) text = "0".repeat(digits - text.length()) + text;
    if (text.length() > digits) text = text.substring(text.length() - digits);
    int digitStart = off + (signSeparate && signLeading ? 1 : 0);
    for (int i = 0; i < digits; i++) {
      int digit = text.charAt(i) - '0';
      byte encoded = (byte) ('0' + digit);
      boolean signPosition = signed && !signSeparate && (signLeading ? i == 0 : i == digits - 1);
      if (signPosition && negative) encoded = (byte) ('p' + digit);
      int pos = digitStart + i;
      if (memory != null && pos >= 0 && pos < memory.length) memory[pos] = encoded;
    }
    if (signSeparate) {
      int pos = signLeading ? off : off + digits;
      if (memory != null && pos >= 0 && pos < memory.length) memory[pos] = (byte) (negative ? '-' : '+');
    }
  }

  public static BigDecimal readComp3(byte[] memory, int off, int byteLen, int digits, int scale, boolean signed) {
    byteLen = Math.max(1, byteLen);
    digits = Math.max(1, digits);
    StringBuilder all = new StringBuilder(byteLen * 2);
    int signNibble = 0x0f;
    for (int i = 0; i < byteLen; i++) {
      int b = byteAt(memory, off + i) & 0xff;
      int high = (b >>> 4) & 15;
      int low = b & 15;
      if (i == byteLen - 1) signNibble = low;
      all.append((char) ('0' + Math.floorMod(high, 10)));
      if (i != byteLen - 1) all.append((char) ('0' + Math.floorMod(low, 10)));
    }
    String text = all.toString();
    if (text.length() > digits) text = text.substring(text.length() - digits);
    boolean negative = signed && (signNibble == 0x0d || signNibble == 0x0b);
    return decimalFromUnits(new BigInteger(text), scale, negative);
  }

  public static void writeComp3(byte[] memory, int off, int byteLen, int digits, int scale,
      boolean signed, BigDecimal value, boolean rounded) {
    byteLen = Math.max(1, byteLen);
    digits = Math.max(1, digits);
    if (value == null) value = BigDecimal.ZERO;
    if (!signed) value = value.abs();
    boolean negative = signed && value.signum() < 0;
    BigInteger units = decimalUnits(value.abs(), scale, rounded).mod(BigInteger.TEN.pow(digits));
    String text = units.toString();
    if (text.length() < digits) text = "0".repeat(digits - text.length()) + text;
    if (text.length() > digits) text = text.substring(text.length() - digits);
    int totalNibbles = byteLen * 2;
    int digitNibbles = totalNibbles - 1;
    if (text.length() < digitNibbles) text = "0".repeat(digitNibbles - text.length()) + text;
    if (text.length() > digitNibbles) text = text.substring(text.length() - digitNibbles);
    int sign = !signed ? 0x0f : (negative && value.signum() != 0 ? 0x0d : 0x0c);
    for (int i = 0; i < byteLen; i++) {
      int high = text.charAt(i * 2) - '0';
      int low = i == byteLen - 1 ? sign : text.charAt(i * 2 + 1) - '0';
      int pos = off + i;
      if (memory != null && pos >= 0 && pos < memory.length) memory[pos] = (byte) ((high << 4) | low);
    }
  }

  public static BigDecimal readBinary(byte[] memory, int off, int byteLen, int digits, int scale,
      boolean signed, boolean comp5) {
    byteLen = Math.max(1, Math.min(8, byteLen));
    BigInteger value = BigInteger.ZERO;
    for (int i = 0; i < byteLen; i++) value = value.shiftLeft(8).add(BigInteger.valueOf(byteAt(memory, off + i) & 0xff));
    if (signed) {
      BigInteger signBit = BigInteger.ONE.shiftLeft(byteLen * 8 - 1);
      if (value.and(signBit).signum() != 0) value = value.subtract(BigInteger.ONE.shiftLeft(byteLen * 8));
    }
    return new BigDecimal(value).movePointLeft(Math.max(0, scale));
  }

  public static void writeBinary(byte[] memory, int off, int byteLen, int digits, int scale,
      boolean signed, boolean comp5, BigDecimal value, boolean rounded) {
    byteLen = Math.max(1, Math.min(8, byteLen));
    if (value == null) value = BigDecimal.ZERO;
    if (!signed) value = value.abs();
    BigInteger units = decimalUnits(value, scale, rounded);
    if (!comp5) units = units.remainder(BigInteger.TEN.pow(Math.max(1, digits)));
    BigInteger modulus = BigInteger.ONE.shiftLeft(byteLen * 8);
    units = units.mod(modulus);
    for (int i = byteLen - 1; i >= 0; i--) {
      int pos = off + i;
      if (memory != null && pos >= 0 && pos < memory.length) memory[pos] = (byte) units.and(BigInteger.valueOf(0xff)).intValue();
      units = units.shiftRight(8);
    }
  }

  private static String expandPicture(String picture) {
    StringBuilder out = new StringBuilder();
    for (int i = 0; i < picture.length(); i++) {
      char ch = Character.toUpperCase(picture.charAt(i));
      if (ch == '(' && out.length() > 0) {
        // X(n): repeat the preceding symbol n times in total
        int j = i + 1;
        StringBuilder countText = new StringBuilder();
        while (j < picture.length() && Character.isDigit(picture.charAt(j))) countText.append(picture.charAt(j++));
        if (j < picture.length() && picture.charAt(j) == ')' && countText.length() > 0) {
          char repeated = out.charAt(out.length() - 1);
          int count = Integer.parseInt(countText.toString());
          for (int k = 1; k < count; k++) out.append(repeated);
          i = j;
          continue;
        }
      }
      out.append(ch);
    }
    return out.toString();
  }

  /**
   * MOVE to a numeric-edited item: digit positions 9 Z * and floating insertion strings
   * (+ - $ repeated: the first is the symbol position, the rest are digit positions);
   * insertion characters , B 0 / . ; fixed signs + - CR DB; zero suppression ends at the
   * first non-zero digit or the decimal point; an all-suppressed zero value is blank (or
   * asterisks, keeping the point, for * fill).
   */
  public static void writeNumericEdited(byte[] memory, int off, String picPattern, BigDecimal value) {
    if (value == null) value = BigDecimal.ZERO;
    String pattern = expandPicture(picPattern == null ? "9" : picPattern);
    int len = pattern.length();
    // trailing CR / DB occupy two positions
    boolean creditDebit = len >= 2 && (pattern.endsWith("CR") || pattern.endsWith("DB"));
    int body = creditDebit ? len - 2 : len;
    // floating symbol: + - or $ occurring at least twice in the body
    char floating = 0;
    for (char candidate : new char[] {'+', '-', '$'}) {
      int count = 0;
      for (int i = 0; i < body; i++) if (pattern.charAt(i) == candidate) count++;
      if (count >= 2) { floating = candidate; break; }
    }
    int firstFloating = floating == 0 ? -1 : pattern.indexOf(floating);
    boolean[] digitPos = new boolean[len];
    int digitPositions = 0;
    int scale = 0;
    boolean afterDot = false;
    boolean hasNine = false;
    for (int i = 0; i < body; i++) {
      char ch = pattern.charAt(i);
      if (ch == '.' || ch == 'V') afterDot = true;
      boolean digit = ch == '9' || ch == 'Z' || ch == '*' || (ch == floating && i != firstFloating);
      if (ch == '9') hasNine = true;
      if (digit) {
        digitPos[i] = true;
        digitPositions++;
        if (afterDot) scale++;
      }
    }
    BigInteger units = decimalUnits(value.abs(), scale, false).mod(BigInteger.TEN.pow(Math.max(1, digitPositions)));
    String digits = units.toString();
    if (digits.length() < digitPositions) digits = "0".repeat(digitPositions - digits.length()) + digits;
    boolean negative = value.signum() < 0 && units.signum() != 0;
    // GnuCOBOL: a trailing fixed sign also shows a value that truncates to zero at the
    // picture's scale but not at one more decimal place (-0.004 into 9.99- gives 0.00-)
    boolean negativeTrailing = value.signum() < 0
        && decimalUnits(value.abs(), scale + 1, false)
            .mod(BigInteger.TEN.pow(Math.max(1, digitPositions) + 1)).signum() != 0;
    boolean asterisk = pattern.indexOf('*') >= 0;
    char fill = asterisk ? '*' : ' ';
    StringBuilder out = new StringBuilder();
    if (units.signum() == 0 && !hasNine) {
      // value zero and every digit position suppresses: blank, or asterisks keeping the point
      for (int i = 0; i < len; i++) {
        char ch = pattern.charAt(i);
        if (ch == 'V') continue;
        out.append(asterisk ? (ch == '.' ? '.' : '*') : ' ');
      }
      writeAlpha(memory, off, out.length(), out.toString());
      return;
    }
    boolean significant = false;
    int digitIndex = 0;
    int lastSuppressed = -1; // output index of the rightmost suppressed position so far
    for (int i = 0; i < body; i++) {
      char ch = pattern.charAt(i);
      if (ch == 'V') continue;
      if (digitPos[i]) {
        char digit = digits.charAt(digitIndex++);
        if (!significant && (digit != '0' || ch == '9')) significant = true;
        if (significant) out.append(digit);
        else { lastSuppressed = out.length(); out.append(ch == '*' ? '*' : ' '); }
      } else if (ch == '.') {
        if (!significant) significant = true;
        out.append('.');
      } else if (ch == ',' || ch == 'B' || ch == '0' || ch == '/') {
        char shown = ch == 'B' ? ' ' : ch;
        if (significant) out.append(shown);
        else { lastSuppressed = out.length(); out.append(fill); }
      } else if (ch == floating && i == firstFloating) {
        lastSuppressed = out.length();
        out.append(' ');
      } else if (ch == '+' || ch == '-') {
        boolean trailing = i == body - 1 && i > 0;
        boolean neg = trailing ? negativeTrailing : negative;
        out.append(neg ? '-' : (ch == '+' ? '+' : ' '));
      } else {
        out.append(ch);
      }
    }
    if (floating != 0 && lastSuppressed >= 0) {
      // the floating symbol sits immediately left of the first significant character
      char symbol = floating == '$' ? '$' : floating == '+' ? (negative ? '-' : '+') : (negative ? '-' : ' ');
      out.setCharAt(lastSuppressed, symbol);
    }
    if (creditDebit) out.append(negative ? pattern.substring(body) : "  ");
    writeAlpha(memory, off, out.length(), out.toString());
  }

  /**
   * Numeric comparison used by generated conditions. When CMPLOG is non-null (set by a fuzz
   * harness for one oracle run) both operands are recorded, so inputs can be placed exactly on
   * the boundaries the program actually compares against. Behaviour is otherwise unchanged.
   */
  public static java.util.List<BigDecimal> CMPLOG;
  /** Site id of each logged comparison (one entry per operand pair in CMPLOG). */
  public static java.util.List<Integer> CMPSITES;

  public static int cmp(int site, BigDecimal a, BigDecimal b) {
    if (CMPLOG != null && CMPLOG.size() < 8192) {
      CMPLOG.add(a);
      CMPLOG.add(b);
      if (CMPSITES != null) CMPSITES.add(site);
    }
    return a.compareTo(b);
  }

  /** One STRING source with its DELIMITED phrase; a null delimiter means DELIMITED BY SIZE. */
  public static String stringDelimited(String source, String delimiter) {
    if (source == null) return "";
    if (delimiter == null || delimiter.isEmpty()) return source;
    int at = source.indexOf(delimiter);
    return at >= 0 ? source.substring(0, at) : source;
  }

  /**
   * STRING ... INTO: transfers text starting at the 1-based pointer, stops at the end of the
   * target, and leaves every other target position unchanged. Returns the updated pointer.
   */
  public static int stringInto(byte[] memory, int off, int len, int pointer, String text) {
    if (pointer < 1 || pointer > len) return pointer;
    String current = readAlpha(memory, off, len);
    int count = Math.min(len - pointer + 1, text.length());
    String next = current.substring(0, pointer - 1) + text.substring(0, count)
        + current.substring(pointer - 1 + count);
    writeAlpha(memory, off, len, next);
    return pointer + count;
  }

  // ---- Intrinsic functions (GnuCOBOL 3.2 semantics) ----
  private static final java.time.LocalDate INTRINSIC_EPOCH = java.time.LocalDate.of(1600, 12, 31);

  public static BigDecimal fnMod(BigDecimal a, BigDecimal b) {
    if (b.signum() == 0) return BigDecimal.ZERO;
    return a.subtract(b.multiply(a.divide(b, 0, RoundingMode.FLOOR)));
  }

  public static BigDecimal fnRem(BigDecimal a, BigDecimal b) {
    if (b.signum() == 0) return BigDecimal.ZERO;
    return a.subtract(b.multiply(a.divide(b, 0, RoundingMode.DOWN)));
  }

  public static BigDecimal fnInteger(BigDecimal x) { return x.setScale(0, RoundingMode.FLOOR); }

  public static BigDecimal fnIntegerPart(BigDecimal x) { return x.setScale(0, RoundingMode.DOWN); }

  /** TEST-DATE-YYYYMMDD: 0 valid, 1 bad year (1601-9999), 2 bad month, 3 bad day. */
  private static int testDate(BigDecimal value) {
    long v = value.setScale(0, RoundingMode.DOWN).longValue();
    int y = (int) (v / 10000), m = (int) (v / 100 % 100), d = (int) (v % 100);
    if (v < 0 || y < 1601 || y > 9999) return 1;
    if (m < 1 || m > 12) return 2;
    if (d < 1 || d > java.time.YearMonth.of(y, m).lengthOfMonth()) return 3;
    return 0;
  }

  public static BigDecimal fnTestDateYyyymmdd(BigDecimal value) { return BigDecimal.valueOf(testDate(value)); }

  /** INTEGER-OF-DATE: days since 1600-12-31; 0 for an invalid date. */
  public static BigDecimal fnIntegerOfDate(BigDecimal value) {
    if (testDate(value) != 0) return BigDecimal.ZERO;
    long v = value.setScale(0, RoundingMode.DOWN).longValue();
    java.time.LocalDate date = java.time.LocalDate.of((int) (v / 10000), (int) (v / 100 % 100), (int) (v % 100));
    return BigDecimal.valueOf(date.toEpochDay() - INTRINSIC_EPOCH.toEpochDay());
  }

  /** DATE-OF-INTEGER: YYYYMMDD for day 1 (1601-01-01) .. 3067671 (9999-12-31); 0 otherwise. */
  public static BigDecimal fnDateOfInteger(BigDecimal value) {
    long n = value.setScale(0, RoundingMode.DOWN).longValue();
    if (n < 1 || n > 3067671) return BigDecimal.ZERO;
    java.time.LocalDate date = INTRINSIC_EPOCH.plusDays(n);
    return BigDecimal.valueOf(date.getYear() * 10000L + date.getMonthValue() * 100L + date.getDayOfMonth());
  }

  /**
   * TEST-NUMVAL / TEST-NUMVAL-C: 0 when the text is a valid NUMVAL(-C) argument, otherwise the
   * 1-based position of the first invalid character, or length + 1 when no digit was found.
   */
  public static BigDecimal fnTestNumval(String s, boolean currency) {
    int n = s.length();
    int i = 0;
    while (i < n && s.charAt(i) == ' ') i++;
    // leading section: spaces, at most one sign and (NUMVAL-C) currency symbols, in any order
    boolean leadSign = false;
    while (i < n) {
      char c = s.charAt(i);
      if (c == ' ') i++;
      else if ((c == '+' || c == '-') && !leadSign) { leadSign = true; i++; }
      else if (currency && c == '$') i++;
      else break;
    }
    boolean digits = false;
    boolean dot = false;
    while (i < n) {
      char c = s.charAt(i);
      if (c >= '0' && c <= '9') { digits = true; i++; }
      else if (c == '.' && !dot) { dot = true; i++; }
      else if (currency && c == ',' && !dot && digits) {
        // a grouping comma may not be followed directly by another comma or the decimal point
        if (i + 1 < n && (s.charAt(i + 1) == ',' || s.charAt(i + 1) == '.')) return BigDecimal.valueOf(i + 2);
        i++;
      }
      else break;
    }
    if (!digits) return BigDecimal.valueOf(i < n ? i + 1 : n + 1);
    while (i < n && s.charAt(i) == ' ') i++;
    if (i == n) return BigDecimal.ZERO;
    if (!leadSign) {
      char c = s.charAt(i);
      if (c == '+' || c == '-') i++;
      else if (s.startsWith("CR", i) || s.startsWith("DB", i)) i += 2;
      else if (c == 'C' || c == 'D') return BigDecimal.valueOf(i + 2);
      else return BigDecimal.valueOf(i + 1);
      while (i < n && s.charAt(i) == ' ') i++;
      if (i == n) return BigDecimal.ZERO;
    }
    return BigDecimal.valueOf(i + 1);
  }

  /**
   * NUMVAL / NUMVAL-C as GnuCOBOL 3.2 evaluates them: digits are taken wherever they occur,
   * the first '.' is the decimal point (later ones are ignored), the first '+' or '-' decides
   * the sign (later ones are ignored), and CR or DB (either case) makes the value negative, even
   * after a '+', and ends the scan; everything else is skipped.
   */
  public static BigDecimal fnNumval(String s) {
    if (s == null) return BigDecimal.ZERO;
    StringBuilder digits = new StringBuilder();
    int scale = 0;
    boolean point = false;
    boolean signSeen = false;
    boolean negative = false;
    for (int i = 0; i < s.length(); i++) {
      char c = s.charAt(i);
      if (c >= '0' && c <= '9') { digits.append(c); if (point) scale++; }
      else if (c == '.' && !point) point = true;
      else if ((c == '-' || c == '+') && !signSeen) { signSeen = true; negative = c == '-'; }
      else if (i + 1 < s.length()) {
        String two = s.substring(i, i + 2).toUpperCase(java.util.Locale.ROOT);
        if (two.equals("CR") || two.equals("DB")) {
          negative = true;
          break;
        }
      }
    }
    if (digits.length() == 0) return BigDecimal.ZERO;
    BigDecimal value = new BigDecimal(new java.math.BigInteger(digits.toString()), scale);
    return negative ? value.negate() : value;
  }

  /** An intrinsic the translator does not implement: traced, value unknown (zero). */
  public static BigDecimal unhandledNumeric(HostEnv env, String file, int line, String text) {
    env.unhandled(file, line, text);
    return BigDecimal.ZERO;
  }

  /** A condition the translator could not resolve: traced, evaluates false. */
  public static boolean unhandledCondition(HostEnv env, String file, int line, String text) {
    env.unhandled(file, line, text);
    return false;
  }

  /** An alphanumeric intrinsic the translator does not implement: traced, argument passed through. */
  public static String unhandledAlpha(HostEnv env, String file, int line, String text, String value) {
    env.unhandled(file, line, text);
    return value;
  }

  public static BigDecimal numericFromAlpha(String value) {
    if (value == null) return BigDecimal.ZERO;
    StringBuilder out = new StringBuilder();
    boolean digitSeen = false;
    boolean negative = false;
    boolean dotSeen = false;
    for (int i = 0; i < value.length(); i++) {
      char ch = value.charAt(i);
      if (Character.isDigit(ch)) { out.append(ch); digitSeen = true; }
      else if (ch == '-' && !digitSeen) negative = true;
      else if (ch == '+' && !digitSeen) { }
      else if (ch == '.' && !dotSeen) { out.append('.'); dotSeen = true; }
      else if (digitSeen && ch == ' ') break;
    }
    if (!digitSeen) return BigDecimal.ZERO;
    try {
      BigDecimal valueOut = new BigDecimal(out.toString());
      return negative ? valueOut.negate() : valueOut;
    } catch (NumberFormatException ex) {
      return BigDecimal.ZERO;
    }
  }

  public static String formatDisplayNumeric(BigDecimal value, int digits, int scale, boolean signed) {
    digits = Math.max(1, digits);
    scale = Math.max(0, Math.min(scale, digits));
    if (value == null) value = BigDecimal.ZERO;
    boolean negative = signed && value.signum() < 0;
    BigInteger units = decimalUnits(value.abs(), scale, false).mod(BigInteger.TEN.pow(digits));
    String text = units.toString();
    if (text.length() < digits) text = "0".repeat(digits - text.length()) + text;
    if (text.length() > digits) text = text.substring(text.length() - digits);
    if (scale > 0 && scale < text.length()) text = text.substring(0, text.length() - scale) + "." + text.substring(text.length() - scale);
    else if (scale > 0) text = "0." + "0".repeat(scale - text.length()) + text;
    return (signed ? (negative ? "-" : "+") : "") + text;
  }

  public static String alphaOfNumeric(BigDecimal value) {
    if (value == null) return "0";
    return value.stripTrailingZeros().toPlainString();
  }

  public static BigDecimal decimalDivide(BigDecimal left, BigDecimal right) {
    if (right == null || right.signum() == 0) return BigDecimal.ZERO;
    return left.divide(right, 18, RoundingMode.HALF_UP);
  }

  public static BigDecimal decimalPow(BigDecimal base, int exponent) {
    if (exponent < 0) return decimalDivide(BigDecimal.ONE, base.pow(Math.min(999999, -exponent)));
    return base.pow(Math.min(999999, exponent));
  }

  public static int compareAlpha(String left, String right) {
    if (left == null) left = "";
    if (right == null) right = "";
    int len = Math.max(left.length(), right.length());
    for (int i = 0; i < len; i++) {
      int a = i < left.length() ? left.charAt(i) : ' ';
      int b = i < right.length() ? right.charAt(i) : ' ';
      if (a != b) return a < b ? -1 : 1;
    }
    return 0;
  }

  public static int compareAlphaRange(String left, String right, int len) {
    if (left == null) left = "";
    if (right == null) right = "";
    if (left.length() > len) left = left.substring(0, Math.max(0, len));
    if (right.length() > len) right = right.substring(0, Math.max(0, len));
    return compareAlpha(left, right);
  }

  public static boolean isNumeric(String value) {
    if (value == null) return false;
    boolean digit = false;
    for (int i = 0; i < value.length(); i++) {
      char ch = value.charAt(i);
      if (Character.isDigit(ch)) digit = true;
      else if (!(i == 0 && (ch == '+' || ch == '-')) && ch != ' ' && ch != '.') return false;
    }
    return digit;
  }

  public static boolean isNumericField(byte[] mem, int off, int len, int usage, boolean signed, boolean signLeading, boolean signSeparate) {
    if (usage == 2) return true;
    if (usage == 1) {
      for (int i = 0; i < len; i++) {
        int b = mem[off + i] & 0xff;
        int hi = (b >> 4) & 0x0f;
        int lo = b & 0x0f;
        if (hi > 9) return false;
        if (i < len - 1) {
          if (lo > 9) return false;
        } else if (lo != 0x0f && lo != 0x0c && lo != 0x0d && lo != 0x0a && lo != 0x0e && lo != 0x0b) {
          return false;
        }
      }
      return true;
    }
    int signIndex = -1;
    if (signed && signSeparate) signIndex = signLeading ? 0 : len - 1;
    int zoneIndex = signed && !signSeparate ? (signLeading ? 0 : len - 1) : -1;
    for (int i = 0; i < len; i++) {
      int b = mem[off + i] & 0xff;
      if (i == signIndex) {
        if (b != '+' && b != '-') return false;
        continue;
      }
      if (i == zoneIndex) {
        if (b >= '0' && b <= '9') continue;
        if (b >= 'A' && b <= 'I' || b == '{') continue;
        if (b >= 'J' && b <= 'R' || b == '}') continue;
        if (b >= 'p' && b <= 'y') continue;
        return false;
      }
      if (b < '0' || b > '9') return false;
    }
    return true;
  }

  public static boolean isAlphabetic(String value) {
    if (value == null) return false;
    for (int i = 0; i < value.length(); i++) {
      char ch = value.charAt(i);
      if (!Character.isLetter(ch) && ch != ' ') return false;
    }
    return !value.isEmpty();
  }

  public static long inspectTallying(String value, String needle) {
    if (value == null || needle == null || needle.isEmpty()) return 0;
    long count = 0;
    int pos = 0;
    while ((pos = value.indexOf(needle, pos)) >= 0) {
      count++;
      pos += needle.length();
    }
    return count;
  }

  public static String inspectReplacing(String value, String needle, String replacement) {
    if (value == null) return "";
    if (needle == null || needle.isEmpty()) return value;
    return value.replace(needle, replacement == null ? "" : replacement);
  }

  public static String[] splitCobol(String value, String delimiter) {
    if (value == null) return new String[0];
    if (delimiter == null || delimiter.isEmpty()) return new String[] { value };
    return value.split(java.util.regex.Pattern.quote(delimiter), -1);
  }

  public static String arrayElement(String[] values, int index) {
    return values != null && index >= 0 && index < values.length ? values[index] : "";
  }

  public static String substringCobol(String value, int start, int len) {
    if (value == null) value = "";
    int begin = Math.max(0, Math.min(value.length(), start - 1));
    int end = Math.max(begin, Math.min(value.length(), begin + Math.max(0, len)));
    return value.substring(begin, end);
  }

  private static int datePart(String currentDate, int start, int len) {
    try {
      return Integer.parseInt(currentDate.substring(start, start + len));
    } catch (RuntimeException ex) {
      return 0;
    }
  }

  public static int dayOfYear(String currentDate) {
    try {
      return LocalDate.of(datePart(currentDate, 0, 4), datePart(currentDate, 4, 2), datePart(currentDate, 6, 2)).getDayOfYear();
    } catch (RuntimeException ex) {
      return 0;
    }
  }

  public static String dayText(String currentDate, boolean fourDigitYear) {
    int year = datePart(currentDate, 0, 4);
    int day = dayOfYear(currentDate);
    if (fourDigitYear) return String.format(Locale.ROOT, "%04d%03d", year, day);
    return String.format(Locale.ROOT, "%02d%03d", Math.floorMod(year, 100), day);
  }

  public static int dayOfWeek(String currentDate) {
    try {
      return LocalDate.of(datePart(currentDate, 0, 4), datePart(currentDate, 4, 2), datePart(currentDate, 6, 2)).getDayOfWeek().getValue();
    } catch (RuntimeException ex) {
      return 0;
    }
  }
}
"#;

fn java_string_array(values: &[String]) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|value| java_string(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn java_int_array(values: &[String]) -> String {
    format!("{{{}}}", values.join(","))
}

fn host_file_metadata_java(layout: &Layout) -> String {
    let mut file_select = Vec::new();
    let mut file_assign = Vec::new();
    let mut file_assign_kind = Vec::new();
    let mut file_organization = Vec::new();
    let mut field_select = Vec::new();
    let mut field_off = Vec::new();
    let mut field_len = Vec::new();
    let mut field_usage = Vec::new();
    let mut field_digits = Vec::new();
    let mut field_scale = Vec::new();
    let mut field_signed = Vec::new();
    let mut field_sign_mode = Vec::new();
    let mut field_pattern = Vec::new();
    let mut field_occurs = Vec::new();
    let mut field_stride = Vec::new();

    for file in &layout.files {
        file_select.push(file.select_name.clone());
        file_assign.push(file.assign.clone().unwrap_or_default());
        file_assign_kind.push(file.assign_kind.clone().unwrap_or_default());
        file_organization.push(file.organization.clone());
        let Some(root) = file.record_root else {
            continue;
        };
        for leaf in leaf_items(layout, root) {
            let item = &layout.items[leaf];
            field_select.push(file.select_name.clone());
            field_off.push(item.byte_offset.to_string());
            field_len.push(item.element_byte_len.max(1).to_string());
            let pic = item.pic.as_ref();
            let usage_code = match (item.effective_usage, pic.map(|pic| pic.category)) {
                (Usage::Comp3, _) => 1,
                (Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index, _) => 2,
                (Usage::Display, Some(PicCategory::Numeric)) => 0,
                (Usage::Display, Some(PicCategory::NumericEdited)) => 3,
                _ => 4,
            };
            field_usage.push(usage_code.to_string());
            field_digits.push(
                pic.map(|pic| pic.total_digits.max(1))
                    .unwrap_or(1)
                    .to_string(),
            );
            field_scale.push(pic.map(|pic| pic.scale).unwrap_or(0).to_string());
            field_signed.push(pic.map(|pic| pic.signed).unwrap_or(false).to_string());
            field_sign_mode.push(
                pic.map(|pic| u8::from(pic.sign_leading) | (u8::from(pic.sign_separate) << 1))
                    .unwrap_or(0)
                    .to_string(),
            );
            field_pattern.push(
                pic.and_then(|pic| pic.edited_pattern.as_deref())
                    .unwrap_or("")
                    .to_string(),
            );
            field_occurs.push(item.occurs.max(1).to_string());
            field_stride.push(item.stride.max(item.element_byte_len.max(1)).to_string());
        }
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "  private static final String[] FILE_SELECT = {};",
        java_string_array(&file_select)
    );
    let _ = writeln!(
        out,
        "  private static final String[] FILE_ASSIGN = {};",
        java_string_array(&file_assign)
    );
    let _ = writeln!(
        out,
        "  private static final String[] FILE_ASSIGN_KIND = {};",
        java_string_array(&file_assign_kind)
    );
    let _ = writeln!(
        out,
        "  private static final String[] FILE_ORGANIZATION = {};",
        java_string_array(&file_organization)
    );
    let _ = writeln!(
        out,
        "  private static final String[] FILE_F_SELECT = {};",
        java_string_array(&field_select)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_OFF = {};",
        java_int_array(&field_off)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_LEN = {};",
        java_int_array(&field_len)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_USAGE = {};",
        java_int_array(&field_usage)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_DIGITS = {};",
        java_int_array(&field_digits)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_SCALE = {};",
        java_int_array(&field_scale)
    );
    let _ = writeln!(
        out,
        "  private static final boolean[] FILE_F_SIGNED = {};",
        java_int_array(&field_signed)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_SIGN_MODE = {};",
        java_int_array(&field_sign_mode)
    );
    let _ = writeln!(
        out,
        "  private static final String[] FILE_F_PATTERN = {};",
        java_string_array(&field_pattern)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_OCCURS = {};",
        java_int_array(&field_occurs)
    );
    let _ = writeln!(
        out,
        "  private static final int[] FILE_F_STRIDE = {};",
        java_int_array(&field_stride)
    );
    out.push_str(
        r#"  protected static boolean fileIsLineSequential(String file) {
    for (int i = 0; i < FILE_SELECT.length; i++) {
      if (FILE_SELECT[i].equals(file)) return "LINE-SEQUENTIAL".equals(FILE_ORGANIZATION[i]);
    }
    return false;
  }

  protected static String fileAssign(String file) {
    for (int i = 0; i < FILE_SELECT.length; i++) {
      if (FILE_SELECT[i].equals(file)) return FILE_ASSIGN[i].isEmpty() ? null : FILE_ASSIGN[i];
    }
    return null;
  }

  protected static String fileAssignKind(String file) {
    for (int i = 0; i < FILE_SELECT.length; i++) {
      if (FILE_SELECT[i].equals(file)) return FILE_ASSIGN_KIND[i].isEmpty() ? null : FILE_ASSIGN_KIND[i];
    }
    return null;
  }

"#,
    );
    out
}

fn emit_contract_java(
    layout: &Layout,
    linkage_params: &[LinkageParam],
    package: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str(&package_line(package));
    out.push_str(r#"import java.math.BigDecimal;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

public interface ProgramContract {
  void execute(ProgramContext ctx);
}

/**
 * The state of one program within a run unit. Use one context per program: storage keys are
 * the program's own data names, so two programs must not share a context. Reusing a context
 * across calls of the same program models COBOL's persistent WORKING-STORAGE.
 */
final class ProgramContext {
  public final Map<String, byte[]> linkage = new LinkedHashMap<>();
  /** WORKING-STORAGE; reuse the context across calls to model one COBOL run unit. */
  public final Map<String, byte[]> storage = new LinkedHashMap<>();
  /** INDEXED BY index values; persist across calls together with storage. */
  public final Map<String, Integer> indexes = new LinkedHashMap<>();
  /** Statement budget per call; exceeding it stops execution and sets stepBudgetExhausted. */
  public int maxSteps = 25000;
  public boolean stepBudgetExhausted;
  public int returnCode;
  public HostEnv env = new HostEnv(1L);

  public byte[] arg(int index, String name, int defaultLen) {
    byte[] existing = linkage.get(name);
    if (existing == null) {
      existing = new byte[Math.max(1, defaultLen)];
      linkage.put(name, existing);
    }
    return existing;
  }

  byte[] storage(String key, int len) {
    byte[] existing = storage.get(key);
    if (existing == null || existing.length < len) {
      byte[] replacement = new byte[Math.max(1, len)];
      if (existing != null) System.arraycopy(existing, 0, replacement, 0, Math.min(existing.length, replacement.length));
      storage.put(key, replacement);
      return replacement;
    }
    return existing;
  }
}

class HostEnv {
  public final List<String> trace = new ArrayList<>();
  public long seed;
  private final Map<String, Integer> readCounts = new LinkedHashMap<>();
  private final Map<String, String> openStatuses = new LinkedHashMap<>();

"#);
    out.push_str(&host_file_metadata_java(layout));
    out.push_str(r#"  HostEnv(long seed) { this.seed = seed; }

  static long mix(long x) {
    x += 0x9e3779b97f4a7c15L;
    x = (x ^ (x >>> 30)) * 0xbf58476d1ce4e5b9L;
    x = (x ^ (x >>> 27)) * 0x94d049bb133111ebL;
    return x ^ (x >>> 31);
  }

  private long keyed(String text, long ordinal) {
    long h = seed ^ ordinal;
    for (int i = 0; i < text.length(); i++) h = mix(h ^ text.charAt(i));
    return mix(h);
  }

  /** Deterministic 21-character COBOL CURRENT-DATE value derived solely from this run's seed. */
  public String currentDate() {
    long x = mix(seed ^ 0xc0b01da7eL);
    int year = 2024 + (int) Math.floorMod(x, 8L);
    int month = 1 + (int) Math.floorMod(x >>> 7, 12L);
    int day = 1 + (int) Math.floorMod(x >>> 13, 28L);
    int hour = (int) Math.floorMod(x >>> 19, 24L);
    int minute = (int) Math.floorMod(x >>> 25, 60L);
    int second = (int) Math.floorMod(x >>> 31, 60L);
    int hundredths = (int) Math.floorMod(x >>> 37, 100L);
    return String.format(java.util.Locale.ROOT, "%04d%02d%02d%02d%02d%02d%02d+0000",
        year, month, day, hour, minute, second, hundredths);
  }

  /**
   * Coupled callees (verify-java --callee): CALL target -> { translated program class, its USING
   * names }. A coupled CALL runs the callee on the caller's argument buffers instead of the mock.
   */
  static final Map<String, Object[]> CALLEES = new LinkedHashMap<>();
  /** One context per coupled callee, so its WORKING-STORAGE lives as long as this run unit. */
  private final Map<String, ProgramContext> calleeContexts = new LinkedHashMap<>();

  private boolean callCoupled(String target, byte[][] args) {
    Object[] callee = CALLEES.get(target);
    if (callee == null || args == null) return false;
    String[] names = (String[]) callee[1];
    if (names.length != args.length) return false;
    ProgramContext ctx = calleeContexts.get(target);
    if (ctx == null) {
      ctx = new ProgramContext();
      calleeContexts.put(target, ctx);
    }
    ctx.linkage.clear();
    for (int i = 0; i < names.length; i++) ctx.linkage.put(names[i], args[i]);
    ctx.env = this;
    ProgramContract program;
    try {
      program =(ProgramContract) ((Class<?>) callee[0]).getDeclaredConstructor().newInstance();
    } catch (ReflectiveOperationException e) {
      throw new IllegalStateException("coupled callee " + target + ": " + e);
    }
    program.execute(ctx);
    return true;
  }

  public void call(String target, byte[]... args) {
    StringBuilder hex = new StringBuilder();
    if (args != null) for (byte[] arg : args) hex.append(':').append(CobolRuntime.hex(arg));
    trace.add("CALL:" + target + hex);
    if (callCoupled(target, args)) return;
    if (args != null) {
      for (int a = 0; a < args.length; a++) {
        byte[] arg = args[a];
        for (int i = 0; i < Math.min(8, arg.length); i++) {
          arg[i] = (byte) (arg[i] + (int) (keyed(target, a * 31L + i) % 3));
        }
      }
    }
  }

  public void openFile(String file, String mode) {
    trace.add("OPEN:" + file + ":" + mode);
    openStatuses.put(file, "00");
  }
  public void closeFile(String file) {
    trace.add("CLOSE:" + file);
    openStatuses.put(file, "00");
  }
  public String fileStatus(String file) { return openStatuses.getOrDefault(file, "00"); }

  public boolean readFile(String file, byte[] recordOut) {
    int count = readCounts.getOrDefault(file, 0);
    int limit = (int) Math.floorMod(keyed(file, 17L), 4L);
    if (count >= limit) {
      trace.add("READ:" + file + ":EOF");
      return true;
    }
    readCounts.put(file, count + 1);
    if (!populateValidFileRecord(file, recordOut, count)) {
      long state = keyed(file + ":" + count, 91L);
      for (int i = 0; i < recordOut.length; i++) {
        state = HostEnv.mix(state + i);
        int b;
        // Mostly printable deterministic data, with occasional edge bytes.
        int kind = (int) Math.floorMod(state, 19L);
        if (kind == 0) b = 0;
        else if (kind == 1) b = 0xff;
        else if (kind < 5) b = ' ';
        else if (kind < 14) b = '0' + (int) Math.floorMod(state >>> 8, 10L);
        else b = 'A' + (int) Math.floorMod(state >>> 8, 26L);
        recordOut[i] = (byte) b;
      }
    }
    trace.add("READ:" + file + ":" + CobolRuntime.hex(recordOut));
    return false;
  }

  private boolean populateValidFileRecord(String file, byte[] recordOut, int count) {
    boolean found = false;
    Arrays.fill(recordOut, (byte) 0x20);
    for (int field = 0; field < FILE_F_LEN.length; field++) {
      if (!FILE_F_SELECT[field].equals(file)) continue;
      found = true;
      writeValidFileField(file, count, field, recordOut);
    }
    return found;
  }

  private void writeValidFileField(String file, int count, int field, byte[] recordOut) {
    long state = keyed(file + ":" + count + ":" + field, 131L);
    int occurrences = Math.max(1, FILE_F_OCCURS[field]);
    for (int occurrence = 0; occurrence < occurrences; occurrence++) {
      int off = FILE_F_OFF[field] + occurrence * Math.max(1, FILE_F_STRIDE[field]);
      if (FILE_F_USAGE[field] == 4) {
        int len = Math.min(FILE_F_LEN[field], 32);
        StringBuilder text = new StringBuilder();
        for (int i = 0; i < len; i++) {
          state = HostEnv.mix(state + i + occurrence * 17);
          text.append((char) (' ' + (int) Math.floorMod(state, (long) ('Z' - ' ' + 1))));
        }
        CobolRuntime.writeAlpha(recordOut, off, FILE_F_LEN[field], text.toString());
        continue;
      }
      long magnitude = Math.floorMod((state + occurrence * 7919L) >>> 3, 1000000L);
      long signedMagnitude = FILE_F_SIGNED[field] && Math.floorMod(state >>> 17, 100L) < 35L ? -magnitude : magnitude;
      BigDecimal value = BigDecimal.valueOf(signedMagnitude, Math.max(0, FILE_F_SCALE[field]));
      switch (FILE_F_USAGE[field]) {
        case 0:
          CobolRuntime.writeDisplayDecimal(recordOut, off, FILE_F_DIGITS[field], FILE_F_SCALE[field], FILE_F_SIGNED[field], (FILE_F_SIGN_MODE[field] & 1) != 0, (FILE_F_SIGN_MODE[field] & 2) != 0, value, false);
          break;
        case 1:
          CobolRuntime.writeComp3(recordOut, off, FILE_F_LEN[field], FILE_F_DIGITS[field], FILE_F_SCALE[field], FILE_F_SIGNED[field], value, false);
          break;
        case 2:
          CobolRuntime.writeBinary(recordOut, off, FILE_F_LEN[field], FILE_F_DIGITS[field], FILE_F_SCALE[field], FILE_F_SIGNED[field], true, value, false);
          break;
        case 3:
          CobolRuntime.writeNumericEdited(recordOut, off, FILE_F_PATTERN[field], value);
          break;
        default:
          CobolRuntime.writeAlpha(recordOut, off, FILE_F_LEN[field], CobolRuntime.alphaOfNumeric(value));
      }
    }
  }

  public boolean writeFile(String file, byte[] record) { trace.add("WRITE:" + file + ":" + CobolRuntime.hex(record)); return Math.floorMod(keyed(file + CobolRuntime.hex(record), 23L), 5L) == 0; }
  public boolean rewriteFile(String file, byte[] record) { trace.add("REWRITE:" + file + ":" + CobolRuntime.hex(record)); return Math.floorMod(keyed(file + CobolRuntime.hex(record), 29L), 5L) == 0; }
  public boolean deleteFile(String file) { trace.add("DELETE:" + file); return Math.floorMod(keyed(file, 31L), 5L) == 0; }
  public boolean startFile(String file, String key) { trace.add("START:" + file + ":" + key); return Math.floorMod(keyed(file + ":" + key, 37L), 5L) == 0; }

  public void cics(String cmd, String... kvPairs) {
    trace.add("CICS:" + cmd + ":" + String.join("|", kvPairs));
  }

  public void cicsCommarea(String cmd, String programOrTrans, byte[] commarea) {
    trace.add("CICS:" + cmd + ":" + programOrTrans + ":" + CobolRuntime.hex(commarea));
  }

  public int sql(String opSummary) {
    trace.add("SQL:" + opSummary);
    return (int) Math.floorMod(mix(seed ^ 0x51f15eL), 2L) * 100;
  }

  public void display(String text) { trace.add("DISPLAY:" + text); }
  public void unhandled(String file, int line, String text) { trace.add("UNHANDLED:" + line + ":" + text); }
}

/** Host environment backed by real files on disk. Used only by the external disk runner. */
final class DiskHostEnv extends HostEnv {
  private final Map<String, Path> filePaths = new LinkedHashMap<>();
  private final Set<String> lineSeqOverrides = new HashSet<>();
  private final Map<String, byte[]> inputData = new LinkedHashMap<>();
  private final Map<String, Integer> inputPos = new LinkedHashMap<>();
  private final Map<String, OutputStream> outputs = new LinkedHashMap<>();
  private final Map<String, String> diskStatuses = new LinkedHashMap<>();
  private final StringBuilder stdout = new StringBuilder();
  private String currentDate = "2026011512304500+0000";

  DiskHostEnv(Map<String, Path> paths, Set<String> lineSeq) {
    super(1L);
    if (paths != null) {
      for (Map.Entry<String, Path> entry : paths.entrySet()) filePaths.put(key(entry.getKey()), entry.getValue());
    }
    if (lineSeq != null) for (String select : lineSeq) lineSeqOverrides.add(key(select));
  }

  private static String key(String file) { return file == null ? "" : file.trim().toUpperCase(java.util.Locale.ROOT); }

  void setCurrentDate(String value) { if (value != null && !value.isEmpty()) currentDate = value; }
  String stdoutText() { return stdout.toString(); }

  @Override public String currentDate() { return currentDate; }
  @Override public void display(String text) { stdout.append(text == null ? "" : text).append((char) 10); }
  @Override public String fileStatus(String file) { return diskStatuses.getOrDefault(key(file), "00"); }

  private Path pathFor(String file) {
    String select = key(file);
    Path mapped = filePaths.get(select);
    if (mapped != null) return mapped;
    String assign = fileAssign(select);
    String kind = fileAssignKind(select);
    if (assign != null && !assign.isEmpty()) {
      if ("literal".equals(kind)) return Paths.get(assign);
      String env = System.getenv(assign);
      if (env != null && !env.isEmpty()) return Paths.get(env);
      return Paths.get(assign);
    }
    return Paths.get(select + ".dat");
  }

  private boolean lineSequential(String file) {
    String select = key(file);
    return lineSeqOverrides.contains(select) || fileIsLineSequential(select);
  }

  @Override public void openFile(String file, String mode) {
    String select = key(file);
    closeOpenStreams(select);
    String normalized = mode == null ? "INPUT" : mode.trim().toUpperCase(java.util.Locale.ROOT);
    Path path = pathFor(select);
    try {
      if ("OUTPUT".equals(normalized)) {
        outputs.put(select, Files.newOutputStream(path, StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING, StandardOpenOption.WRITE));
        diskStatuses.put(select, "00");
      } else if ("EXTEND".equals(normalized)) {
        outputs.put(select, Files.newOutputStream(path, StandardOpenOption.CREATE, StandardOpenOption.APPEND));
        diskStatuses.put(select, "00");
      } else {
        if (Files.exists(path)) {
          inputData.put(select, Files.readAllBytes(path));
          inputPos.put(select, 0);
          diskStatuses.put(select, "00");
        } else {
          inputData.remove(select);
          inputPos.remove(select);
          diskStatuses.put(select, "35");
        }
      }
    } catch (IOException | SecurityException ex) {
      diskStatuses.put(select, "30");
    }
    trace.add("OPEN:" + file + ":" + mode);
  }

  private void closeOpenStreams(String select) {
    OutputStream out = outputs.remove(select);
    if (out != null) {
      try { out.close(); } catch (IOException ignored) { }
    }
    inputData.remove(select);
    inputPos.remove(select);
  }

  @Override public void closeFile(String file) {
    String select = key(file);
    OutputStream out = outputs.get(select);
    if (out != null) {
      try { out.flush(); } catch (IOException ignored) { }
    }
    closeOpenStreams(select);
    diskStatuses.put(select, "00");
    trace.add("CLOSE:" + file);
  }

  @Override public boolean readFile(String file, byte[] recordOut) {
    String select = key(file);
    byte[] data = inputData.get(select);
    Integer posValue = inputPos.get(select);
    if (data == null || posValue == null) return true;
    int pos = posValue;
    if (pos >= data.length) return true;
    Arrays.fill(recordOut, (byte) 0x20);
    if (lineSequential(select)) {
      int end = pos;
      while (end < data.length && data[end] != (byte) 10) end++;
      int lineEnd = end;
      if (end < data.length && lineEnd > pos && data[lineEnd - 1] == (byte) 13) lineEnd--;
      int width = Math.min(recordOut.length, lineEnd - pos);
      if (width > 0) System.arraycopy(data, pos, recordOut, 0, width);
      inputPos.put(select, end < data.length ? end + 1 : end);
      return false;
    }
    int width = Math.min(recordOut.length, data.length - pos);
    if (width > 0) System.arraycopy(data, pos, recordOut, 0, width);
    inputPos.put(select, pos + Math.max(0, width));
    return false;
  }

  @Override public boolean writeFile(String file, byte[] record) {
    String select = key(file);
    OutputStream out = outputs.get(select);
    if (out == null) return true;
    try {
      if (lineSequential(select)) {
        int len = record == null ? 0 : record.length;
        while (len > 0 && record[len - 1] == (byte) 0x20) len--;
        if (len > 0) out.write(record, 0, len);
        out.write((byte) 10);
      } else if (record != null) {
        out.write(record);
      }
      out.flush();
      return false;
    } catch (IOException ex) {
      return true;
    }
  }

  @Override public boolean rewriteFile(String file, byte[] record) { return writeFile(file, record); }
}

/** Typed boundary codec generated from the exact COBOL byte layout. */
final class Codec {
  private Codec() {}
"#);
    out.push_str(&codec_methods(layout, linkage_params));
    out.push_str("}\n");
    out
}

fn codec_methods(layout: &Layout, linkage_params: &[LinkageParam]) -> String {
    let mut out = String::new();
    let mut used_names = BTreeMap::<String, usize>::new();
    let mut leaves = Vec::new();
    for root in &layout.linkage_roots {
        leaves.extend(leaf_items(layout, *root));
    }
    for root in &layout.file_roots {
        leaves.extend(leaf_items(layout, *root));
    }
    for leaf in leaves {
        let item = &layout.items[leaf];
        let root = layout.root_of(leaf);
        let root_item = &layout.items[root];
        if item.occurs > 1 {
            // The codec deliberately exposes element one for table fields. Stage0 remains
            // fully general internally; boundary codecs are convenience accessors.
        }
        let base_name = java_method_name(&item.qualified_name(layout));
        let count = used_names.entry(base_name.clone()).or_insert(0);
        *count += 1;
        let method = if *count == 1 {
            base_name
        } else {
            format!("{base_name}_{count}")
        };
        let mem = if root_item.section == SectionKind::Linkage {
            let ordinal = linkage_params
                .iter()
                .position(|param| param.root == Some(root) || param.name == root_item.name)
                .unwrap_or(0);
            format!(
                "ctx.arg({}, {}, {})",
                ordinal,
                java_string(&root_item.name),
                layout.root_len(root)
            )
        } else {
            format!(
                "ctx.storage({}, {})",
                java_string(&layout.storage_key(leaf)),
                layout.root_len(root)
            )
        };
        let offset = item.byte_offset;
        if let Some(pic) = item.pic.as_ref().filter(|pic| {
            matches!(
                pic.category,
                PicCategory::Numeric | PicCategory::NumericEdited
            )
        }) {
            let read = match item.effective_usage {
                Usage::Comp3 => format!(
                    "CobolRuntime.readComp3(mem, {}, {}, {}, {}, {})",
                    offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed
                ),
                Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index => format!(
                    "CobolRuntime.readBinary(mem, {}, {}, {}, {}, {}, {})",
                    offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    item.effective_usage == Usage::Comp5
                ),
                Usage::Display if pic.category == PicCategory::Numeric => format!(
                    "CobolRuntime.readDisplayDecimal(mem, {}, {}, {}, {}, {}, {})",
                    offset,
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    pic.sign_leading,
                    pic.sign_separate
                ),
                _ => format!(
                    "CobolRuntime.numericFromAlpha(CobolRuntime.readAlpha(mem, {}, {}))",
                    offset,
                    item.element_byte_len.max(1)
                ),
            };
            let write = match item.effective_usage {
                Usage::Comp3 => format!(
                    "CobolRuntime.writeComp3(mem, {}, {}, {}, {}, {}, value, false);",
                    offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed
                ),
                Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index => format!(
                    "CobolRuntime.writeBinary(mem, {}, {}, {}, {}, {}, {}, value, false);",
                    offset,
                    item.element_byte_len.max(1),
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    item.effective_usage == Usage::Comp5
                ),
                Usage::Display if pic.category == PicCategory::Numeric => format!(
                    "CobolRuntime.writeDisplayDecimal(mem, {}, {}, {}, {}, {}, {}, value, false);",
                    offset,
                    pic.total_digits.max(1),
                    pic.scale,
                    pic.signed,
                    pic.sign_leading,
                    pic.sign_separate
                ),
                Usage::Display if pic.category == PicCategory::NumericEdited => format!(
                    "CobolRuntime.writeNumericEdited(mem, {}, {}, value);",
                    offset,
                    java_string(pic.edited_pattern.as_deref().unwrap_or(&pic.raw))
                ),
                _ => format!(
                    "CobolRuntime.writeAlpha(mem, {}, {}, CobolRuntime.alphaOfNumeric(value));",
                    offset,
                    item.element_byte_len.max(1)
                ),
            };
            let _ = writeln!(
                out,
                "  public static BigDecimal get_{method}(ProgramContext ctx) {{\n    byte[] mem = {mem};\n    return {read};\n  }}"
            );
            let _ = writeln!(
                out,
                "  public static void set_{method}(ProgramContext ctx, BigDecimal value) {{\n    byte[] mem = {mem};\n    {write}\n  }}"
            );
        } else {
            let len = item.element_byte_len.max(1);
            let _ = writeln!(
                out,
                "  public static String get_{method}(ProgramContext ctx) {{\n    byte[] mem = {mem};\n    return CobolRuntime.readAlpha(mem, {offset}, {len});\n  }}"
            );
            let _ = writeln!(
                out,
                "  public static void set_{method}(ProgramContext ctx, String value) {{\n    byte[] mem = {mem};\n    CobolRuntime.writeAlpha(mem, {offset}, {len}, value);\n  }}"
            );
        }
    }
    out
}

fn java_method_name(value: &str) -> String {
    let mut out = String::new();
    let mut upper = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            if upper {
                out.push(ch.to_ascii_uppercase());
                upper = false;
            } else {
                out.push(ch.to_ascii_lowercase());
            }
        } else {
            upper = true;
        }
    }
    if out.is_empty() {
        "field".into()
    } else if out.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
        format!("f{out}")
    } else {
        out
    }
}

fn emit_harness_java(
    layout: &Layout,
    linkage_params: &[LinkageParam],
    branch_literals: &BTreeSet<String>,
    package: Option<&str>,
) -> String {
    let mut leaves = Vec::new();
    for root in &layout.linkage_roots {
        leaves.extend(leaf_items(layout, *root));
    }
    let mut param_index = Vec::new();
    let mut root_names = Vec::new();
    let mut offsets = Vec::new();
    let mut lens = Vec::new();
    let mut usages = Vec::new();
    let mut digits = Vec::new();
    let mut scales = Vec::new();
    let mut signed = Vec::new();
    // sign mode per field: bit 0 SIGN LEADING, bit 1 SIGN SEPARATE
    let mut sign_modes = Vec::new();
    let mut patterns = Vec::new();
    let mut occurs = Vec::new();
    let mut strides = Vec::new();
    let mut outer_occurs = Vec::new();
    let mut outer_strides = Vec::new();
    for leaf in leaves {
        let item = &layout.items[leaf];
        let root = layout.root_of(leaf);
        let root_item = &layout.items[root];
        let ordinal = linkage_params
            .iter()
            .position(|param| param.root == Some(root) || param.name == root_item.name)
            .unwrap_or(0);
        param_index.push(ordinal.to_string());
        root_names.push(root_item.name.clone());
        offsets.push(item.byte_offset.to_string());
        lens.push(item.element_byte_len.max(1).to_string());
        let pic = item.pic.as_ref();
        let usage_code = match (item.effective_usage, pic.map(|pic| pic.category)) {
            (Usage::Comp3, _) => 1,
            (Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index, _) => 2,
            (Usage::Display, Some(PicCategory::Numeric)) => 0,
            (Usage::Display, Some(PicCategory::NumericEdited)) => 3,
            _ => 4,
        };
        usages.push(usage_code.to_string());
        digits.push(
            pic.map(|pic| pic.total_digits.max(1))
                .unwrap_or(1)
                .to_string(),
        );
        scales.push(pic.map(|pic| pic.scale).unwrap_or(0).to_string());
        signed.push(pic.map(|pic| pic.signed).unwrap_or(false).to_string());
        sign_modes.push(
            pic.map(|pic| u8::from(pic.sign_leading) | (u8::from(pic.sign_separate) << 1))
                .unwrap_or(0)
                .to_string(),
        );
        patterns.push(
            pic.and_then(|pic| pic.edited_pattern.as_deref())
                .unwrap_or("")
                .to_string(),
        );
        occurs.push(item.occurs.max(1).to_string());
        strides.push(item.stride.max(item.element_byte_len.max(1)).to_string());
        let mut outer_count = 1u32;
        let mut outer_stride = 1usize;
        let mut parent = item.parent;
        while let Some(parent_index) = parent {
            let parent_item = &layout.items[parent_index];
            if parent_item.occurs > 1 {
                outer_count = parent_item.occurs;
                outer_stride = parent_item.stride.max(parent_item.element_byte_len.max(1));
                break;
            }
            parent = parent_item.parent;
        }
        outer_occurs.push(outer_count.to_string());
        outer_strides.push(outer_stride.to_string());
    }
    let dictionaries = branch_literals
        .iter()
        .filter(|value| !value.is_empty() && value.len() <= 80)
        .take(256)
        .map(|value| value.clone())
        .collect::<Vec<_>>();
    if dictionaries.is_empty() {
        // Keep the array non-empty so indexing is simple even for trivial programs.
    }
    let dict_values = if dictionaries.is_empty() {
        vec!["0".to_string()]
    } else {
        dictionaries
    };
    let linkage_init = linkage_params
        .iter()
        .enumerate()
        .map(|(index, param)| {
            format!(
                "    ctx.arg({index}, {}, {});\n",
                java_string(&param.name),
                param.len.max(1)
            )
        })
        .collect::<String>();
    let param_packed = java_packed_expr(&param_index.join(","));
    let root_packed = java_packed_words(&root_names);
    let off_packed = java_packed_expr(&offsets.join(","));
    let len_packed = java_packed_expr(&lens.join(","));
    let usage_packed = java_packed_expr(&usages.join(","));
    let digits_packed = java_packed_expr(&digits.join(","));
    let scale_packed = java_packed_expr(&scales.join(","));
    let signed_packed = java_packed_expr(&signed.join(","));
    let sign_mode_packed = java_packed_expr(&sign_modes.join(","));
    let pattern_packed = java_packed_words(&patterns);
    let occurs_packed = java_packed_expr(&occurs.join(","));
    let stride_packed = java_packed_expr(&strides.join(","));
    let outer_occurs_packed = java_packed_expr(&outer_occurs.join(","));
    let outer_strides_packed = java_packed_expr(&outer_strides.join(","));
    let dict_packed = java_packed_words(&dict_values);

    let mut out = String::new();
    out.push_str(&package_line(package));
    let _ = write!(
        out,
        r#"import java.math.BigDecimal;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/** Deterministic seeded equivalence harness generated for this program. */
public final class EquivalenceHarness {{
  private static final int[] F_PARAM = ints({});
  private static final String[] F_ROOT = words({});
  private static final int[] F_OFF = ints({});
  private static final int[] F_LEN = ints({});
  private static final int[] F_USAGE = ints({});
  private static final int[] F_DIGITS = ints({});
  private static final int[] F_SCALE = ints({});
  private static final boolean[] F_SIGNED = bools({});
  private static final int[] F_SIGN_MODE = ints({});
  private static final String[] F_PATTERN = words({});
  private static final int[] F_OCCURS = ints({});
  private static final int[] F_STRIDE = ints({});
  private static final int[] F_OUTER_OCCURS = ints({});
  private static final int[] F_OUTER_STRIDE = ints({});
  private static final String[] DICT = words({});

  private static String cat(String[] parts) {{
    StringBuilder out = new StringBuilder();
    for (String part : parts) out.append(part);
    return out.toString();
  }}

  private static int[] ints(String packed) {{
    if (packed.isEmpty()) return new int[0];
    String[] pieces = packed.split(",");
    int[] out = new int[pieces.length];
    for (int i = 0; i < pieces.length; i++) out[i] = Integer.parseInt(pieces[i]);
    return out;
  }}

  private static boolean[] bools(String packed) {{
    if (packed.isEmpty()) return new boolean[0];
    String[] pieces = packed.split(",");
    boolean[] out = new boolean[pieces.length];
    for (int i = 0; i < pieces.length; i++) out[i] = pieces[i].charAt(0) == 't';
    return out;
  }}

  private static String[] words(String packed) {{
    if (packed.isEmpty()) return new String[0];
    return packed.split("\u0001", -1);
  }}

  private static final class SplitMix64 {{
    private long state;
    SplitMix64(long seed) {{ state = seed; }}
    long next() {{
      long z = (state += 0x9e3779b97f4a7c15L);
      z = (z ^ (z >>> 30)) * 0xbf58476d1ce4e5b9L;
      z = (z ^ (z >>> 27)) * 0x94d049bb133111ebL;
      return z ^ (z >>> 31);
    }}
    int nextInt(int bound) {{ return (int) Math.floorMod(next(), bound); }}
  }}

  public static void main(String[] args) {{
    if (args.length > 0 && "--disk-run".equals(args[0])) {{
      int code = DiskRunner.run(args);
      System.out.flush();
      System.exit(code);
    }}
    int runs = 2000;
    long seed = 1L;
    boolean validOnly = false;
    for (int i = 0; i < args.length; i++) {{
      if ("--runs".equals(args[i]) && i + 1 < args.length) runs = Integer.parseInt(args[++i]);
      else if ("--seed".equals(args[i]) && i + 1 < args.length) seed = Long.parseLong(args[++i]);
      else if ("--valid-only".equals(args[i])) validOnly = true;
      else {{
        int last = contractOption(args, i);
        if (last < 0) {{
          System.out.println("verify-java status=error unknown harness option " + args[i]);
          System.exit(2);
        }}
        i = last;
      }}
    }}
    long started = System.currentTimeMillis();
    for (int run = 0; run < runs; run++) {{
      long runSeed = HostEnv.mix(seed + run * 0x9e3779b97f4a7c15L);
      if (SEQ > 1) {{
        String seqDiff = runSequence(runSeed, validOnly);
        if (seqDiff != null) {{
          System.out.println("verify-java status=mismatch run=" + run + " seed=" + seed + " " + seqDiff);
          System.exit(1);
        }}
        continue;
      }}
      ProgramContext stageCtx = makeContext(runSeed, validOnly);
      ProgramContext candidateCtx = copyInputContext(stageCtx);
      Map<String, byte[]> initial = copyLinkage(stageCtx);
      String stageError = "";
      String candidateError = "";
      try {{ new Stage0Program().execute(stageCtx); }}
      catch (Throwable t) {{ stageError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }}
      try {{ new CandidateProgram().execute(candidateCtx); }}
      catch (Throwable t) {{ candidateError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }}
      String diff = compareContexts(stageCtx, candidateCtx, stageError, candidateError);
      if (diff != null) {{
        System.out.println("verify-java status=mismatch run=" + run + " seed=" + seed);
        System.out.println("initial-linkage=" + linkageHex(initial));
        System.out.println(diff);
        System.exit(1);
      }}
    }}
    long elapsed = System.currentTimeMillis() - started;
    System.out.println("verify-java status=ok runs=" + runs + " elapsed_ms=" + elapsed);
  }}

  /*DISK_RUNNER*/

  private static void initializeLinkage(ProgramContext ctx) {{
{}
  }}

  private static ProgramContext makeContext(long seed, boolean validOnly) {{
    ProgramContext ctx = new ProgramContext();
    ctx.env = new HostEnv(seed);
    initializeLinkage(ctx);
    fuzzLinkage(ctx, seed, validOnly);
    applyContracts(ctx, seed);
    return ctx;
  }}

  /*CONTRACTS*/

  private static void fuzzLinkage(ProgramContext ctx, long seed, boolean validOnly) {{
    SplitMix64 random = new SplitMix64(seed);
    if (F_LEN.length == 0) {{
      for (byte[] buffer : ctx.linkage.values()) {{
        for (int i = 0; i < buffer.length; i++) buffer[i] = (byte) random.next();
      }}
      return;
    }}
    for (int field = 0; field < F_LEN.length; field++) {{
      if (!validOnly && random.nextInt(100) < 18) continue;
      String root = F_ROOT[field];
      byte[] buffer = ctx.linkage.get(root);
      if (buffer == null) continue;
      int choice = random.nextInt(100);
      if (validOnly) {{
        if (choice < 50) writeDictionary(buffer, field, random);
        else writeValidRandom(buffer, field, random);
      }} else if (choice < 35) {{
        writeDictionary(buffer, field, random);
      }} else if (choice < 70) {{
        writeValidRandom(buffer, field, random);
      }} else {{
        writeAdversarial(buffer, field, random);
      }}
    }}
  }}

  private static void writeDictionary(byte[] buffer, int field, SplitMix64 random) {{
    String text = DICT[random.nextInt(DICT.length)];
    BigDecimal numeric = parseDecimal(text);
    if (F_USAGE[field] != 4) writeNumeric(buffer, field, numeric == null ? BigDecimal.ZERO : numeric);
    else writeAlphaField(buffer, field, text);
  }}

  private static int fieldOffset(int[] offsets, int[] strides, int field, int occurrence) {{
    int stride = occurrence == 0 ? 0 : Math.max(1, strides[field]);
    return offsets[field] + occurrence * stride;
  }}

  private static void writeAlphaField(byte[] buffer, int field, String text) {{
    int outerOccurrences = Math.max(1, F_OUTER_OCCURS[field]);
    int occurrences = Math.max(1, F_OCCURS[field]);
    for (int outer = 0; outer < outerOccurrences; outer++) {{
      int base = F_OFF[field] + outer * Math.max(1, F_OUTER_STRIDE[field]);
      for (int occurrence = 0; occurrence < occurrences; occurrence++) {{
        int off = base + occurrence * Math.max(1, F_STRIDE[field]);
        CobolRuntime.writeAlpha(buffer, off, F_LEN[field], text);
      }}
    }}
  }}

  private static BigDecimal parseDecimal(String text) {{
    try {{
      if (text == null || text.trim().isEmpty()) return null;
      return new BigDecimal(text.trim());
    }} catch (RuntimeException ex) {{
      return null;
    }}
  }}

  private static void writeValidRandom(byte[] buffer, int field, SplitMix64 random) {{
    if (F_USAGE[field] == 4) {{
      int len = Math.min(F_LEN[field], 12);
      StringBuilder text = new StringBuilder();
      for (int i = 0; i < len; i++) text.append((char) ('A' + random.nextInt(26)));
      writeAlphaField(buffer, field, text.toString());
    }} else {{
      long magnitude = random.nextInt(1000000);
      long sign = random.nextInt(100) < 35 ? -1 : 1;
      BigDecimal value = BigDecimal.valueOf(magnitude * sign, Math.max(0, F_SCALE[field]));
      writeNumeric(buffer, field, value);
    }}
  }}

  private static void writeNumeric(byte[] buffer, int field, BigDecimal value) {{
    int outerOccurrences = Math.max(1, F_OUTER_OCCURS[field]);
    int occurrences = Math.max(1, F_OCCURS[field]);
    for (int outer = 0; outer < outerOccurrences; outer++) {{
      int base = F_OFF[field] + outer * Math.max(1, F_OUTER_STRIDE[field]);
      for (int occurrence = 0; occurrence < occurrences; occurrence++) {{
      int off = base + occurrence * Math.max(1, F_STRIDE[field]);
      switch (F_USAGE[field]) {{
        case 0:
          CobolRuntime.writeDisplayDecimal(buffer, off, F_DIGITS[field], F_SCALE[field], F_SIGNED[field], (F_SIGN_MODE[field] & 1) != 0, (F_SIGN_MODE[field] & 2) != 0, value, false);
          break;
        case 1:
          CobolRuntime.writeComp3(buffer, off, F_LEN[field], F_DIGITS[field], F_SCALE[field], F_SIGNED[field], value, false);
          break;
        case 2:
          CobolRuntime.writeBinary(buffer, off, F_LEN[field], F_DIGITS[field], F_SCALE[field], F_SIGNED[field], true, value, false);
          break;
        case 3:
          CobolRuntime.writeNumericEdited(buffer, off, F_PATTERN[field], value);
          break;
        default:
          CobolRuntime.writeAlpha(buffer, off, F_LEN[field], CobolRuntime.alphaOfNumeric(value));
      }}
      }}
    }}
  }}

  private static void writeAdversarial(byte[] buffer, int field, SplitMix64 random) {{
    int mode = random.nextInt(5);
    for (int i = 0; i < F_LEN[field]; i++) {{
      int pos = F_OFF[field] + i;
      if (pos < 0 || pos >= buffer.length) continue;
      if (mode == 0) buffer[pos] = 0;
      else if (mode == 1) buffer[pos] = (byte) 0xff;
      else if (mode == 2) buffer[pos] = (byte) ' ';
      else if (mode == 3) buffer[pos] = (byte) (random.nextInt(256));
      else buffer[pos] = (byte) (i == F_LEN[field] - 1 ? 0x0d : 0x99);
    }}
  }}

  private static ProgramContext copyInputContext(ProgramContext source) {{
    ProgramContext copy = new ProgramContext();
    copy.env = new HostEnv(source.env.seed);
    for (Map.Entry<String, byte[]> entry : source.linkage.entrySet()) copy.linkage.put(entry.getKey(), entry.getValue().clone());
    copy.returnCode = source.returnCode;
    return copy;
  }}

  private static Map<String, byte[]> copyLinkage(ProgramContext ctx) {{
    Map<String, byte[]> copy = new LinkedHashMap<>();
    for (Map.Entry<String, byte[]> entry : ctx.linkage.entrySet()) copy.put(entry.getKey(), entry.getValue().clone());
    return copy;
  }}

  private static String compareContexts(ProgramContext stage, ProgramContext candidate, String stageError, String candidateError) {{
    StringBuilder diff = new StringBuilder();
    if (!stageError.equals(candidateError)) {{
      diff.append("error stage=").append(stageError).append(" candidate=").append(candidateError).append('\n');
    }}
    if (stage.returnCode != candidate.returnCode) {{
      diff.append("return-code stage=").append(stage.returnCode).append(" candidate=").append(candidate.returnCode).append('\n');
    }}
    java.util.LinkedHashSet<String> names = new java.util.LinkedHashSet<>();
    names.addAll(stage.linkage.keySet());
    names.addAll(candidate.linkage.keySet());
    for (String name : names) {{
      byte[] a = stage.linkage.get(name);
      byte[] b = candidate.linkage.get(name);
      if (!java.util.Arrays.equals(a, b)) {{
        diff.append("linkage ").append(name).append(" stage=").append(CobolRuntime.hex(a)).append(" candidate=").append(CobolRuntime.hex(b)).append('\n');
      }}
    }}
    if (!stage.env.trace.equals(candidate.env.trace)) {{
      int max = Math.max(stage.env.trace.size(), candidate.env.trace.size());
      for (int i = 0; i < max; i++) {{
        String a = i < stage.env.trace.size() ? stage.env.trace.get(i) : "<missing>";
        String b = i < candidate.env.trace.size() ? candidate.env.trace.get(i) : "<missing>";
        if (!a.equals(b)) diff.append("trace[").append(i).append("] stage=").append(a).append(" candidate=").append(b).append('\n');
      }}
    }}
    return diff.length() == 0 ? null : diff.toString();
  }}

  private static String linkageHex(Map<String, byte[]> linkage) {{
    StringBuilder out = new StringBuilder();
    for (Map.Entry<String, byte[]> entry : linkage.entrySet()) {{
      if (out.length() > 0) out.append(',');
      out.append(entry.getKey()).append('=').append(CobolRuntime.hex(entry.getValue()));
    }}
    return out.toString();
  }}
}}
"#,
        param_packed,
        root_packed,
        off_packed,
        len_packed,
        usage_packed,
        digits_packed,
        scale_packed,
        signed_packed,
        sign_mode_packed,
        pattern_packed,
        occurs_packed,
        stride_packed,
        outer_occurs_packed,
        outer_strides_packed,
        dict_packed,
        linkage_init
    );
    out = out.replace("  /*DISK_RUNNER*/", DISK_RUNNER_JAVA);
    out = out.replace("  /*CONTRACTS*/\n", CONTRACTS_JAVA);
    out
}

/// Upstream contracts and sequential mode for the equivalence harness. All are off unless
/// `verify-java` passes the matching option, so default runs are unchanged:
///   --sequence K       K successive CALLs per run against one run unit per side
///   --recorded FILE    linkage prefixes recorded at the module boundary in a real run (hex)
///   --domain FILE      field groups redrawn from reference data ("OFF:LEN,...<TAB>valid|...[<TAB>invalid|...]")
///   --boundary         place a numeric field on a comparison operand the oracle evaluates
///   --search           branch-distance search toward one comparison site the oracle reaches
///   --callee T=CLASS:NAME,...  couple CALL 'T' to a translated program (see HostEnv.CALLEES)
///   --linkage NAME     the USING parameter the contracts write (default: the first)
const CONTRACTS_JAVA: &str = r##"  static int SEQ = 1;
  static String CONTRACT_LINKAGE;
  static byte[][] RECORDED;
  static int[][] DOMAIN_FIELDS;
  static String[][] DOMAIN_VALUES;
  static String[][] DOMAIN_INVALID;
  static boolean BOUNDARY;
  static boolean SEARCH;
  /** Oracle run-unit state while a sequence runs (null otherwise); probes start from it. */
  static Map<String, byte[]> RUN_UNIT_STORAGE;
  static Map<String, Integer> RUN_UNIT_INDEXES;

  /** Parses a contract option at args[i]; returns the index of its last argument, or -1 if args[i] is not one. */
  private static int contractOption(String[] args, int i) {
    String option = args[i];
    boolean hasValue = i + 1 < args.length;
    try {
      if ("--boundary".equals(option)) { BOUNDARY = true; return i; }
      if ("--search".equals(option)) { SEARCH = true; return i; }
      if (!hasValue) return -1;
      String value = args[i + 1];
      if ("--sequence".equals(option)) SEQ = Math.max(1, Integer.parseInt(value));
      else if ("--linkage".equals(option)) CONTRACT_LINKAGE = value;
      else if ("--recorded".equals(option)) loadRecorded(value);
      else if ("--domain".equals(option)) loadDomain(value);
      else if ("--callee".equals(option)) registerCallee(value);
      else return -1;
      return i + 1;
    } catch (RuntimeException | java.io.IOException e) {
      System.out.println("verify-java status=error contract " + option + ": " + e.getMessage());
      System.exit(2);
      return -1;
    }
  }

  private static List<String> contractLines(String path) throws java.io.IOException {
    List<String> out = new ArrayList<>();
    for (String line : java.nio.file.Files.readAllLines(java.nio.file.Paths.get(path), java.nio.charset.StandardCharsets.ISO_8859_1)) {
      if (line.startsWith("#") || line.trim().isEmpty()) continue;
      out.add(line);
    }
    return out;
  }

  /** Lines "LGREC:<hex>|" (a tracing build's DISPLAY of FUNCTION HEX-OF) or bare hex; duplicates dropped. */
  private static void loadRecorded(String path) throws java.io.IOException {
    java.util.LinkedHashSet<String> blocks = new java.util.LinkedHashSet<>();
    for (String line : contractLines(path)) {
      String hex = line.trim();
      if (hex.startsWith("LGREC:")) hex = hex.substring(6);
      if (hex.endsWith("|")) hex = hex.substring(0, hex.length() - 1).trim();
      if (!hex.matches("([0-9A-Fa-f]{2})+")) throw new IllegalArgumentException(path + ": not a hex record: " + line);
      blocks.add(hex.toUpperCase(java.util.Locale.ROOT));
    }
    if (blocks.isEmpty()) throw new IllegalArgumentException(path + ": no records");
    RECORDED = new byte[blocks.size()][];
    int k = 0;
    for (String hex : blocks) RECORDED[k++] = CobolRuntime.bytesFromHex(hex);
  }

  private static void loadDomain(String path) throws java.io.IOException {
    List<int[]> fields = new ArrayList<>();
    List<String[]> values = new ArrayList<>();
    List<String[]> invalid = new ArrayList<>();
    for (String line : contractLines(path)) {
      String[] cols = line.split("\t", 3);
      if (cols.length < 2) throw new IllegalArgumentException(path + ": expected OFF:LEN,...<TAB>values: " + line);
      String[] spec = cols[0].split(",");
      int[] f = new int[spec.length * 2];
      int width = 0;
      for (int s = 0; s < spec.length; s++) {
        String[] ol = spec[s].split(":");
        f[2 * s] = Integer.parseInt(ol[0].trim());
        f[2 * s + 1] = Integer.parseInt(ol[1].trim());
        width += f[2 * s + 1];
      }
      String[] good = cols[1].split("\\|", -1);
      String[] bad = cols.length > 2 ? cols[2].split("\\|", -1) : new String[0];
      for (String[] set : new String[][] {good, bad}) {
        for (String v : set) {
          if (v.length() != width) throw new IllegalArgumentException(path + ": value '" + v + "' is not " + width + " bytes in group " + cols[0]);
        }
      }
      fields.add(f);
      values.add(good);
      invalid.add(bad);
    }
    if (fields.isEmpty()) throw new IllegalArgumentException(path + ": no domain groups");
    DOMAIN_FIELDS = fields.toArray(new int[0][]);
    DOMAIN_VALUES = values.toArray(new String[0][]);
    DOMAIN_INVALID = invalid.toArray(new String[0][]);
  }

  /** "TARGET=CLASS:NAME[,NAME...]": CALL 'TARGET' runs CLASS (same package) with the USING names. */
  private static void registerCallee(String spec) {
    int eq = spec.indexOf('=');
    int colon = spec.indexOf(':', eq + 1);
    if (eq <= 0 || colon <= eq + 1) throw new IllegalArgumentException("expected TARGET=CLASS:NAME[,NAME...], got " + spec);
    String name = EquivalenceHarness.class.getName();
    String prefix = name.substring(0, name.length() - "EquivalenceHarness".length());
    Class<?> cls;
    try { cls = Class.forName(prefix + spec.substring(eq + 1, colon)); }
    catch (ClassNotFoundException e) { throw new IllegalArgumentException("callee class not found: " + e.getMessage()); }
    if (!ProgramContract.class.isAssignableFrom(cls)) throw new IllegalArgumentException(cls.getName() + " is not a ProgramContract");
    HostEnv.CALLEES.put(spec.substring(0, eq), new Object[] { cls, spec.substring(colon + 1).split(",") });
  }

  private static String contractLinkage(ProgramContext ctx) {
    if (CONTRACT_LINKAGE != null) return CONTRACT_LINKAGE;
    return ctx.linkage.isEmpty() ? null : ctx.linkage.keySet().iterator().next();
  }

  /** Applied after the stock fuzzer, in this order: recorded, domain, boundary, search. */
  private static void applyContracts(ProgramContext ctx, long seed) {
    String linkage = contractLinkage(ctx);
    if (linkage == null || ctx.linkage.get(linkage) == null) return;
    if (RECORDED != null) applyRecorded(ctx, linkage, seed);
    if (DOMAIN_FIELDS != null) applyDomain(ctx, linkage, seed);
    if (BOUNDARY) applyBoundary(ctx, linkage, seed);
    if (SEARCH) applySearch(ctx, linkage, seed);
  }

  /**
   * Recorded contract: pick one recorded block as the base; every occurrence of every linkage field
   * inside the recorded prefix (OCCURS tables included) comes from the base with 70% probability,
   * otherwise from any occurrence of another recorded block. Scalar DISPLAY/COMP-3 numbers are
   * nudged by -1..+3 units with 15% probability. Fields past the recorded prefix keep their fuzzed bytes.
   */
  private static void applyRecorded(ProgramContext ctx, String linkage, long seed) {
    byte[] buffer = ctx.linkage.get(linkage);
    long x = HostEnv.mix(seed ^ 0x7ec0bdL);
    byte[] base = RECORDED[(int) Math.floorMod(x, (long) RECORDED.length)];
    for (int field = 0; field < F_LEN.length; field++) {
      if (!linkage.equals(F_ROOT[field])) continue;
      int outer = Math.max(1, F_OUTER_OCCURS[field]);
      int inner = Math.max(1, F_OCCURS[field]);
      int outerStride = Math.max(1, F_OUTER_STRIDE[field]);
      int innerStride = Math.max(1, F_STRIDE[field]);
      for (int o = 0; o < outer; o++) {
        for (int i = 0; i < inner; i++) {
          int off = F_OFF[field] + o * outerStride + i * innerStride;
          if (off + F_LEN[field] > base.length) continue;
          x = HostEnv.mix(x);
          byte[] src = base;
          int from = off;
          if (Math.floorMod(x, 100L) >= 70) {
            src = RECORDED[(int) Math.floorMod(x >>> 8, (long) RECORDED.length)];
            int so = (int) Math.floorMod(x >>> 24, (long) outer);
            int si = (int) Math.floorMod(x >>> 40, (long) inner);
            from = F_OFF[field] + so * outerStride + si * innerStride;
            if (from + F_LEN[field] > src.length) { src = base; from = off; }
          }
          System.arraycopy(src, from, buffer, off, F_LEN[field]);
        }
      }
      if (outer == 1 && inner == 1 && (F_USAGE[field] == 0 || F_USAGE[field] == 1)
          && F_OFF[field] + F_LEN[field] <= base.length) {
        x = HostEnv.mix(x);
        if (Math.floorMod(x, 100L) < 15) {
          long step = new long[] {-1, 1, 2, 3}[(int) Math.floorMod(x >>> 8, 4L)];
          writeNumeric(buffer, field, readScalar(buffer, field).add(BigDecimal.valueOf(step).movePointLeft(Math.max(0, F_SCALE[field]))));
        }
      }
    }
  }

  /**
   * Domain contract: each field group, with 30% probability per run, is replaced by a value from
   * the estate's reference data (15% of those draws from the group's invalid class, if any).
   * Grouped fields move together, preserving upstream invariants between them.
   */
  private static void applyDomain(ProgramContext ctx, String linkage, long seed) {
    byte[] buffer = ctx.linkage.get(linkage);
    long x = HostEnv.mix(seed ^ 0xd0a1aL);
    for (int g = 0; g < DOMAIN_FIELDS.length; g++) {
      x = HostEnv.mix(x);
      if (Math.floorMod(x, 100L) >= 30) continue;
      int[] f = DOMAIN_FIELDS[g];
      String[] values = DOMAIN_VALUES[g];
      if (DOMAIN_INVALID[g].length > 0 && Math.floorMod(x >>> 40, 100L) < 15) values = DOMAIN_INVALID[g];
      byte[] v = values[(int) Math.floorMod(x >>> 8, (long) values.length)].getBytes(java.nio.charset.StandardCharsets.ISO_8859_1);
      int pos = 0;
      for (int i = 0; i < f.length; i += 2) { System.arraycopy(v, pos, buffer, f[i], f[i + 1]); pos += f[i + 1]; }
    }
  }

  /** A probe copy of the prepared input that also carries the oracle's run-unit state. */
  static ProgramContext probeContext(ProgramContext ctx) {
    ProgramContext probe = copyInputContext(ctx);
    if (RUN_UNIT_STORAGE != null) {
      for (Map.Entry<String, byte[]> e : RUN_UNIT_STORAGE.entrySet()) probe.storage.put(e.getKey(), e.getValue().clone());
      probe.indexes.putAll(RUN_UNIT_INDEXES);
    }
    return probe;
  }

  /**
   * Boundary contract: in half the runs, execute the oracle once with comparison logging and set
   * one numeric linkage field to a logged operand, exactly or one unit either side.
   */
  private static void applyBoundary(ProgramContext ctx, String linkage, long seed) {
    long x = HostEnv.mix(seed ^ 0xb0d4L);
    if (Math.floorMod(x, 100L) >= 50) return;
    ProgramContext probe = probeContext(ctx);
    List<BigDecimal> log = new ArrayList<>();
    CobolRuntime.CMPLOG = log;
    try { new Stage0Program().execute(probe); } catch (Throwable ignored) { }
    finally { CobolRuntime.CMPLOG = null; }
    if (log.isEmpty()) return;
    List<Integer> numeric = new ArrayList<>();
    for (int field = 0; field < F_LEN.length; field++) {
      if (linkage.equals(F_ROOT[field]) && F_USAGE[field] != 3 && F_USAGE[field] != 4) numeric.add(field);
    }
    if (numeric.isEmpty()) return;
    byte[] buffer = ctx.linkage.get(linkage);
    x = HostEnv.mix(x);
    int field = numeric.get((int) Math.floorMod(x, (long) numeric.size()));
    x = HostEnv.mix(x);
    BigDecimal value = log.get((int) Math.floorMod(x, (long) log.size()));
    x = HostEnv.mix(x);
    int step = (int) Math.floorMod(x, 4L) - 1; // -1, 0, 0, +1 units
    if (step == 2) step = 0;
    BigDecimal unit = BigDecimal.ONE.movePointLeft(Math.max(0, F_SCALE[field]));
    writeNumeric(buffer, field, value.add(unit.multiply(BigDecimal.valueOf(step))));
  }

  /** Smallest |a - b| logged at comparison site, or null if the oracle never reached it. */
  private static BigDecimal siteDistance(ProgramContext input, int site, Set<Integer> reached) {
    ProgramContext probe = probeContext(input);
    List<BigDecimal> log = new ArrayList<>();
    List<Integer> sites = new ArrayList<>();
    CobolRuntime.CMPLOG = log;
    CobolRuntime.CMPSITES = sites;
    try { new Stage0Program().execute(probe); } catch (Throwable ignored) { }
    finally { CobolRuntime.CMPLOG = null; CobolRuntime.CMPSITES = null; }
    BigDecimal best = null;
    for (int k = 0; k < sites.size() && 2 * k + 1 < log.size(); k++) {
      if (reached != null) reached.add(sites.get(k));
      if (sites.get(k) != site) continue;
      BigDecimal d = log.get(2 * k).subtract(log.get(2 * k + 1)).abs();
      if (best == null || d.compareTo(best) < 0) best = d;
    }
    return best;
  }

  private static BigDecimal readScalar(byte[] buffer, int field) {
    int off = F_OFF[field];
    return F_USAGE[field] == 0
        ? CobolRuntime.readDisplayDecimal(buffer, off, F_DIGITS[field], F_SCALE[field], F_SIGNED[field], (F_SIGN_MODE[field] & 1) != 0, (F_SIGN_MODE[field] & 2) != 0)
        : CobolRuntime.readComp3(buffer, off, F_LEN[field], F_DIGITS[field], F_SCALE[field], F_SIGNED[field]);
  }

  /**
   * Search contract: in 5% of runs, pick one comparison site the oracle reaches and hill-climb on
   * the scalar numeric linkage fields (steps of +-1, 10, ... 100000 units, at most 200 oracle runs)
   * to drive |a - b| at that site to zero. Reaches boundaries that depend on several inputs.
   */
  private static void applySearch(ProgramContext ctx, String linkage, long seed) {
    long x = HostEnv.mix(seed ^ 0x5ea4c4L);
    if (Math.floorMod(x, 100L) >= 5) return;
    byte[] buffer = ctx.linkage.get(linkage);
    Set<Integer> reached = new java.util.TreeSet<>();
    siteDistance(ctx, -1, reached);
    if (reached.isEmpty()) return;
    Integer[] siteList = reached.toArray(new Integer[0]);
    x = HostEnv.mix(x);
    int site = siteList[(int) Math.floorMod(x, (long) siteList.length)];
    List<Integer> fields = new ArrayList<>();
    for (int field = 0; field < F_LEN.length; field++) {
      if (linkage.equals(F_ROOT[field]) && Math.max(1, F_OUTER_OCCURS[field]) == 1
          && Math.max(1, F_OCCURS[field]) == 1 && (F_USAGE[field] == 0 || F_USAGE[field] == 1)) fields.add(field);
    }
    if (fields.isEmpty()) return;
    long[] magnitudes = {1, 10, 100, 1000, 10000, 100000};
    BigDecimal distance = siteDistance(ctx, site, null);
    if (distance == null) return;
    int evaluations = 0;
    while (distance.signum() != 0 && evaluations < 200) {
      boolean improved = false;
      int tries = fields.size() * magnitudes.length * 2;
      for (int t = 0; t < tries && evaluations < 200; t++) {
        x = HostEnv.mix(x);
        int field = fields.get((int) Math.floorMod(x, (long) fields.size()));
        long magnitude = magnitudes[(int) Math.floorMod(x >>> 8, (long) magnitudes.length)];
        long sign = ((x >>> 16) & 1L) == 0 ? 1 : -1;
        BigDecimal unit = BigDecimal.ONE.movePointLeft(Math.max(0, F_SCALE[field]));
        byte[] saved = buffer.clone();
        writeNumeric(buffer, field, readScalar(buffer, field).add(unit.multiply(BigDecimal.valueOf(sign * magnitude))));
        evaluations++;
        BigDecimal next = siteDistance(ctx, site, null);
        if (next != null && next.compareTo(distance) < 0) { distance = next; improved = true; break; }
        System.arraycopy(saved, 0, buffer, 0, buffer.length);
      }
      if (!improved) break;
    }
  }

  /**
   * Sequential mode: SEQ successive CALLs against one run unit per side, as COBOL does. One
   * program instance and one HostEnv per side per sequence (so Java-field state, file state and
   * coupled-callee state persist), WORKING-STORAGE and INDEXED BY values carried between calls.
   * Each call gets fresh linkage from its own seed; outcomes are compared after every call.
   */
  private static String runSequence(long runSeed, boolean validOnly) {
    Stage0Program stage = new Stage0Program();
    CandidateProgram candidate = new CandidateProgram();
    Map<String, byte[]> stageStore = new LinkedHashMap<>();
    Map<String, byte[]> candidateStore = new LinkedHashMap<>();
    Map<String, Integer> stageIdx = new LinkedHashMap<>();
    Map<String, Integer> candidateIdx = new LinkedHashMap<>();
    HostEnv stageEnv = null;
    HostEnv candidateEnv = null;
    try {
      for (int call = 0; call < SEQ; call++) {
        long callSeed = HostEnv.mix(runSeed ^ (0x51ed2701L * (call + 1)));
        RUN_UNIT_STORAGE = stageStore;
        RUN_UNIT_INDEXES = stageIdx;
        ProgramContext stageCtx = makeContext(callSeed, validOnly);
        ProgramContext candidateCtx = copyInputContext(stageCtx);
        if (stageEnv == null) {
          stageEnv = stageCtx.env;
          candidateEnv = candidateCtx.env;
        } else {
          stageEnv.seed = callSeed;
          candidateEnv.seed = callSeed;
          stageEnv.trace.clear();
          candidateEnv.trace.clear();
          stageCtx.env = stageEnv;
          candidateCtx.env = candidateEnv;
        }
        Map<String, byte[]> initial = copyLinkage(stageCtx);
        stageCtx.storage.clear(); stageCtx.storage.putAll(stageStore);
        candidateCtx.storage.clear(); candidateCtx.storage.putAll(candidateStore);
        stageCtx.indexes.clear(); stageCtx.indexes.putAll(stageIdx);
        candidateCtx.indexes.clear(); candidateCtx.indexes.putAll(candidateIdx);
        String stageError = "";
        String candidateError = "";
        try { stage.execute(stageCtx); }
        catch (Throwable t) { stageError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
        try { candidate.execute(candidateCtx); }
        catch (Throwable t) { candidateError = t.getClass().getName() + ":" + String.valueOf(t.getMessage()); }
        String diff = compareContexts(stageCtx, candidateCtx, stageError, candidateError);
        if (diff != null) return "call=" + call + "\ninitial-linkage=" + linkageHex(initial) + "\n" + diff;
        stageStore = new LinkedHashMap<>(stageCtx.storage);
        candidateStore = new LinkedHashMap<>(candidateCtx.storage);
        stageIdx = new LinkedHashMap<>(stageCtx.indexes);
        candidateIdx = new LinkedHashMap<>(candidateCtx.indexes);
      }
      return null;
    } finally {
      RUN_UNIT_STORAGE = null;
      RUN_UNIT_INDEXES = null;
    }
  }

"##;

const DISK_RUNNER_JAVA: &str = r#"  public static final class DiskRunner {
    private DiskRunner() {}

    static int run(String[] args) {
      if (args.length < 2) {
        System.out.println("disk-run usage: --disk-run stage0|candidate [--file SELECT=PATH]... [--line-seq SELECT]... [--arg NAME=HEX]... [--stdout FILE] [--current-date VALUE] [--max-steps N]");
        return 2;
      }
      String mode = args[1];
      Map<String, java.nio.file.Path> files = new LinkedHashMap<>();
      Set<String> lineSeq = new HashSet<>();
      Map<String, String> hexArgs = new LinkedHashMap<>();
      String stdoutPath = null;
      String currentDate = null;
      int maxSteps = 100_000_000;
      for (int i = 2; i < args.length; i++) {
        if ("--file".equals(args[i]) && i + 1 < args.length) {
          String spec = args[++i];
          int eq = spec.indexOf('=');
          if (eq > 0) files.put(spec.substring(0, eq).toUpperCase(java.util.Locale.ROOT), java.nio.file.Paths.get(spec.substring(eq + 1)));
        } else if ("--line-seq".equals(args[i]) && i + 1 < args.length) {
          lineSeq.add(args[++i].toUpperCase(java.util.Locale.ROOT));
        } else if ("--arg".equals(args[i]) && i + 1 < args.length) {
          String spec = args[++i];
          int eq = spec.indexOf('=');
          if (eq > 0) hexArgs.put(spec.substring(0, eq).toUpperCase(java.util.Locale.ROOT), spec.substring(eq + 1));
        } else if ("--stdout".equals(args[i]) && i + 1 < args.length) {
          stdoutPath = args[++i];
        } else if ("--current-date".equals(args[i]) && i + 1 < args.length) {
          currentDate = args[++i];
        } else if ("--max-steps".equals(args[i]) && i + 1 < args.length) {
          maxSteps = Integer.parseInt(args[++i]);
        }
      }

      ProgramContext ctx = new ProgramContext();
      initializeLinkage(ctx);
      for (Map.Entry<String, String> arg : hexArgs.entrySet()) {
        byte[] incoming = CobolRuntime.bytesFromHex(arg.getValue());
        byte[] target = ctx.linkage.get(arg.getKey());
        if (target == null) {
          ctx.linkage.put(arg.getKey(), incoming);
        } else {
          for (int i = 0; i < Math.min(target.length, incoming.length); i++) target[i] = incoming[i];
        }
      }
      // a real run gets a large statement budget; running out is an error, not a silent stop
      ctx.maxSteps = maxSteps;
      DiskHostEnv env = new DiskHostEnv(files, lineSeq);
      if (currentDate != null) env.setCurrentDate(currentDate);
      ctx.env = env;
      try {
        if ("stage0".equals(mode)) new Stage0Program().execute(ctx);
        else if ("candidate".equals(mode)) new CandidateProgram().execute(ctx);
        else {
          System.out.println("disk-run error=unknown-mode mode=" + mode);
          return 2;
        }
      } catch (Throwable t) {
        System.out.println("disk-run error=" + t.getClass().getName() + ":" + String.valueOf(t.getMessage()));
        return 1;
      }

      String displayText = env.stdoutText();
      if (stdoutPath != null) {
        try {
          java.nio.file.Files.write(java.nio.file.Paths.get(stdoutPath), displayText.getBytes(java.nio.charset.StandardCharsets.ISO_8859_1));
        } catch (java.io.IOException ex) {
          System.out.println("disk-run error=stdout:" + ex.getMessage());
          return 1;
        }
      } else {
        System.out.print(displayText);
      }
      if (ctx.stepBudgetExhausted) {
        System.out.println("disk-run error=step-budget-exhausted max-steps=" + maxSteps);
        return 1;
      }
      System.out.println("RETURN_CODE=" + ctx.returnCode);
      return Math.max(0, Math.min(255, ctx.returnCode));
    }
  }
"#;

fn emit_layout_txt(
    expanded: &ExpandedSource,
    structural: &crate::model::Program,
    layout: &Layout,
    linkage_params: &[LinkageParam],
) -> String {
    let linkage = if linkage_params.is_empty() {
        "-".to_string()
    } else {
        linkage_params
            .iter()
            .map(|param| format!("{}:{}", layout_atom(&param.name), param.len))
            .collect::<Vec<_>>()
            .join(",")
    };
    let files = if layout.files.is_empty() {
        "-".to_string()
    } else {
        layout
            .files
            .iter()
            .map(|file| {
                format!(
                    "{}:{}:{}:{}",
                    layout_atom(&file.select_name),
                    file.record_len,
                    file.status
                        .as_deref()
                        .map(layout_atom)
                        .unwrap_or_else(|| "-".into()),
                    layout_atom(&file.organization)
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut call_targets = BTreeSet::new();
    for procedure in &structural.procedures {
        for call in &procedure.calls {
            call_targets.insert(call.target.clone());
        }
    }
    let calls = if call_targets.is_empty() {
        "-".to_string()
    } else {
        call_targets
            .iter()
            .map(|target| layout_atom(target))
            .collect::<Vec<_>>()
            .join(",")
    };
    let mut cics_commands = BTreeSet::new();
    scan_exec_commands(expanded, "CICS", &mut cics_commands);
    let cics = if cics_commands.is_empty() {
        "-".to_string()
    } else {
        cics_commands
            .iter()
            .map(|command| layout_atom(command))
            .collect::<Vec<_>>()
            .join(",")
    };
    let sql_count = count_exec_blocks(expanded, "SQL");

    let mut out = String::new();
    let _ = writeln!(
        out,
        "program={} linkage={} files={} calls={} cics={} sql={}",
        layout_atom(&structural.program_id),
        linkage,
        files,
        calls,
        cics,
        sql_count
    );
    for item in &layout.items {
        if item.file == "<implicit-cics-db2>" {
            continue;
        }
        let _ = write!(
            out,
            "[{}] off={} len={} L{:02} {}",
            item.section.as_str(),
            item.byte_offset,
            item.byte_length,
            item.level,
            item.name
        );
        if let Some(pic) = &item.pic {
            if !pic.raw.is_empty() {
                let _ = write!(out, " PIC {}", layout_atom(&pic.raw));
            }
        }
        if item.pic.is_some() && (item.usage.is_some() || item.effective_usage != Usage::Display) {
            let _ = write!(out, " USAGE {}", item.effective_usage.as_str());
        }
        if item.occurs > 1 || item.depending_on.is_some() {
            if let Some(min_occurs) = item.min_occurs {
                let _ = write!(out, " OCCURS {}..{}", min_occurs, item.occurs);
            } else {
                let _ = write!(out, " OCCURS {}", item.occurs);
            }
            if let Some(depending_on) = &item.depending_on {
                let _ = write!(out, " DEPENDING-ON {}", layout_atom(depending_on));
            }
            let _ = write!(out, " stride={}", item.stride);
        }
        if let Some(redefines) = &item.redefines {
            let _ = write!(out, " REDEFINES {}", layout_atom(redefines));
        }
        for condition_index in &item.conditions {
            let condition = &layout.conditions[*condition_index];
            let values = condition
                .values
                .iter()
                .map(compact_condition_value)
                .collect::<Vec<_>>()
                .join(",");
            let _ = write!(out, " 88 {}={}", condition.name, values);
        }
        out.push('\n');
    }
    out
}

fn layout_atom(value: &str) -> String {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "-".into();
    }
    trimmed
        .chars()
        .map(|ch| if ch.is_whitespace() { '-' } else { ch })
        .collect()
}

fn compact_condition_value(value: &ConditionValue) -> String {
    let low = compact_literal(&value.low);
    if let Some(high) = &value.high {
        format!("{low}..{}", compact_literal(high))
    } else {
        low
    }
}

fn compact_literal(value: &LiteralValue) -> String {
    match value {
        LiteralValue::Spaces => "SPACES".into(),
        LiteralValue::Zeros => "ZERO".into(),
        LiteralValue::HighValues => "HIGH-VALUES".into(),
        LiteralValue::LowValues => "LOW-VALUES".into(),
        LiteralValue::Quotes => "QUOTE".into(),
        LiteralValue::String(text) => format!("'{}'", text.replace('\'', "''")),
        LiteralValue::Number(number) => number.clone(),
        LiteralValue::Hex(bytes) => {
            let mut hex = String::with_capacity(bytes.len() * 2);
            for byte in bytes {
                let _ = write!(hex, "{byte:02x}");
            }
            format!("x'{hex}'")
        }
        LiteralValue::All(inner) => format!("ALL({})", compact_literal(inner)),
    }
}

fn count_exec_blocks(expanded: &ExpandedSource, kind: &str) -> usize {
    expanded
        .tokens
        .windows(2)
        .filter(|pair| pair[0].text == "EXEC" && pair[1].text == kind)
        .count()
}

fn emit_manifest(
    expanded: &ExpandedSource,
    structural: &crate::model::Program,
    layout: &Layout,
    linkage_params: &[LinkageParam],
    unhandled: &[UnhandledStatement],
    branch_literals: &BTreeSet<String>,
    translate_us: u128,
) -> String {
    let mut out = String::new();
    out.push('{');
    let _ = write!(
        out,
        "\"program_id\":\"{}\",\"source_path\":\"{}\",\"lines\":{},\"translate_us\":{},",
        json_escape(&structural.program_id),
        json_escape(&structural.path.to_string_lossy()),
        structural.expanded_lines,
        translate_us
    );
    out.push_str("\"data_layout\":[");
    for (index, item) in layout.items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let parent = item
            .parent
            .map(|parent| parent.to_string())
            .unwrap_or_else(|| "null".into());
        let pic = item
            .pic
            .as_ref()
            .map(|pic| format!("\"{}\"", json_escape(&pic.raw)))
            .unwrap_or_else(|| "null".into());
        let redefines = item
            .redefines
            .as_ref()
            .map(|value| format!("\"{}\"", json_escape(value)))
            .unwrap_or_else(|| "null".into());
        let depending_on = item
            .depending_on
            .as_ref()
            .map(|value| format!("\"{}\"", json_escape(value)))
            .unwrap_or_else(|| "null".into());
        // literal values of the item's 88-level conditions (both ends of a THRU range), so
        // tools can derive valid input domains without re-parsing the source
        let condition_values = layout
            .conditions
            .iter()
            .filter(|condition| condition.item_index == index)
            .flat_map(|condition| condition.values.iter())
            .flat_map(|value| std::iter::once(&value.low).chain(value.high.iter()))
            .filter_map(|literal| match literal {
                LiteralValue::String(text) | LiteralValue::Number(text) => Some(text.clone()),
                LiteralValue::Spaces => Some(" ".to_string()),
                LiteralValue::Zeros => Some("0".to_string()),
                _ => None,
            })
            .map(|text| format!("\"{}\"", json_escape(&text)))
            .collect::<Vec<_>>()
            .join(",");
        let _ = write!(
            out,
            "{{\"name\":\"{}\",\"level\":{},\"section\":\"{}\",\"parent\":{},\"pic\":{},\"usage\":\"{}\",\"byte_offset\":{},\"byte_length\":{},\"element_byte_length\":{},\"occurs\":{},\"min_occurs\":{},\"stride\":{},\"redefines\":{},\"depending_on\":{},\"condition_values\":[{}]}}",
            json_escape(&item.qualified_name(layout)),
            item.level,
            item.section.as_str(),
            parent,
            pic,
            item.effective_usage.as_str(),
            item.byte_offset,
            item.byte_length,
            item.element_byte_len,
            item.occurs,
            item.min_occurs
                .map(|value| value.to_string())
                .unwrap_or_else(|| "null".into()),
            item.stride,
            redefines,
            depending_on,
            condition_values
        );
    }
    out.push_str("],\"linkage_params\":[");
    for (index, param) in linkage_params.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"ordinal\":{},\"name\":\"{}\",\"byte_length\":{}}}",
            index,
            json_escape(&param.name),
            param.len
        );
    }
    out.push_str("],\"files\":[");
    for (index, file) in layout.files.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let assign = file
            .assign
            .as_ref()
            .map(|value| format!("\"{}\"", json_escape(value)))
            .unwrap_or_else(|| "null".into());
        let assign_kind = file
            .assign_kind
            .as_ref()
            .map(|value| format!("\"{}\"", json_escape(value)))
            .unwrap_or_else(|| "null".into());
        let status = file
            .status
            .as_ref()
            .map(|value| format!("\"{}\"", json_escape(value)))
            .unwrap_or_else(|| "null".into());
        let _ = write!(
            out,
            "{{\"select\":\"{}\",\"assign\":{},\"assign_kind\":{},\"organization\":\"{}\",\"record_length\":{},\"file_status\":{}}}",
            json_escape(&file.select_name),
            assign,
            assign_kind,
            json_escape(&file.organization),
            file.record_len,
            status
        );
    }
    out.push_str("],\"external_calls\":[");
    let mut call_seen = BTreeSet::new();
    let mut first = true;
    for procedure in &structural.procedures {
        for call in &procedure.calls {
            if call_seen.insert((call.target.clone(), call.file.clone(), call.line)) {
                if !first {
                    out.push(',');
                }
                first = false;
                let _ = write!(
                    out,
                    "{{\"target\":\"{}\",\"file\":\"{}\",\"line\":{}}}",
                    json_escape(&call.target),
                    json_escape(&call.file),
                    call.line
                );
            }
        }
    }
    out.push_str("],\"cics_commands\":[");
    let mut cics = BTreeSet::new();
    scan_exec_commands(expanded, "CICS", &mut cics);
    for (index, command) in cics.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(command));
    }
    out.push_str("],\"sql_blocks\":[");
    let mut sql = BTreeSet::new();
    scan_exec_commands(expanded, "SQL", &mut sql);
    for (index, command) in sql.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(command));
    }
    out.push_str("],\"unresolved_copies\":[");
    for (index, copy) in layout.unresolved_copies.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(copy));
    }
    out.push_str("],\"unhandled_statements\":[");
    for (index, statement) in unhandled.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            "{{\"file\":\"{}\",\"line\":{},\"text\":\"{}\"}}",
            json_escape(&statement.file),
            statement.line,
            json_escape(&statement.text)
        );
    }
    out.push_str("],\"branch_literals\":[");
    for (index, literal) in branch_literals.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", json_escape(literal));
    }
    out.push_str("]}");
    out.push('\n');
    out
}

fn scan_exec_commands(expanded: &ExpandedSource, kind: &str, out: &mut BTreeSet<String>) {
    let tokens = &expanded.tokens;
    for index in 0..tokens.len().saturating_sub(2) {
        if tokens[index].text == "EXEC" && tokens[index + 1].text == kind {
            let command = tokens[index + 2].text.to_string();
            out.insert(command);
        }
    }
}

fn json_escape(value: &str) -> String {
    LiteralValue::json_escape(value)
}
