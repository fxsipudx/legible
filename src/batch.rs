use crate::{emit, parse, source};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

pub struct BatchOptions<'a> {
    pub root: &'a Path,
    pub out_dir: &'a Path,
    pub copy_paths: &'a [PathBuf],
    pub source_format: &'a str,
    pub encoding: &'a str,
    pub format: &'a str,
    pub jobs: usize,
}

struct BatchResult {
    file: String,
    status: String,
    elapsed_us: u128,
    procedures: usize,
    reachable: usize,
    diagnostics: usize,
    out: String,
    error: Option<String>,
}

pub fn run_batch(options: &BatchOptions<'_>) -> Result<(usize, usize, u128), String> {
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
    let mut parents = BTreeSet::new();
    for file in &files {
        if let Some(parent) = batch_output_path(file, options).parent() {
            parents.insert(parent.to_path_buf());
        }
    }
    for parent in parents {
        fs::create_dir_all(&parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }

    let workers = options.jobs.min(files.len()).max(1);
    let copy_cache = source::CopyCache::new();
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<BatchResult>();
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
                let result = process_one(&files[index], options, copy_cache);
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
            "batch file={} status={} elapsed_us={} procedures={} reachable={} diagnostics={} out={} error={}",
            atom(&result.file),
            result.status,
            result.elapsed_us,
            result.procedures,
            result.reachable,
            result.diagnostics,
            atom(&result.out),
            atom(result.error.as_deref().unwrap_or("-"))
        );
    }
    println!(
        "batch-stats files={} ok={} error={} wall_us={}",
        results.len(),
        results.len().saturating_sub(errors),
        errors,
        started.elapsed().as_micros()
    );
    Ok((results.len(), errors, started.elapsed().as_micros()))
}

fn batch_output_path(path: &Path, options: &BatchOptions<'_>) -> PathBuf {
    let relative = path.strip_prefix(options.root).unwrap_or(path);
    let out_path = options.out_dir.join(relative);
    let extension = if options.format == "jsonl" {
        "jsonl"
    } else {
        "legible"
    };
    let mut out_os = out_path.into_os_string();
    out_os.push(format!(".{extension}"));
    PathBuf::from(out_os)
}

fn process_one(
    path: &Path,
    options: &BatchOptions<'_>,
    copy_cache: &source::CopyCache,
) -> BatchResult {
    let started = Instant::now();
    let relative = path
        .strip_prefix(options.root)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string();
    let out_path = batch_output_path(path, options);
    let out_display = out_path.to_string_lossy().to_string();

    let fail = |error: String| BatchResult {
        file: relative.clone(),
        status: "error".into(),
        elapsed_us: started.elapsed().as_micros(),
        procedures: 0,
        reachable: 0,
        diagnostics: 0,
        out: out_display.clone(),
        error: Some(error),
    };

    let expanded = match source::expand_source_with_encoding(
        path,
        options.copy_paths,
        options.source_format,
        options.encoding,
        copy_cache,
        false,
    ) {
        Ok(expanded) => expanded,
        Err(err) => return fail(err.to_string()),
    };
    let expand_us = started.elapsed().as_micros();
    let analyze_started = Instant::now();
    let mut program = parse::analyze(expanded, path.to_path_buf());
    let analyze_us = analyze_started.elapsed().as_micros();
    program.elapsed_us = started.elapsed().as_micros();
    let emit_started = Instant::now();
    let rendered = if options.format == "jsonl" {
        emit::emit_jsonl(&program)
    } else {
        emit::emit_text(&program)
    };
    let emit_us = emit_started.elapsed().as_micros();
    let write_started = Instant::now();
    let write_result = fs::write(&out_path, rendered);
    let write_us = write_started.elapsed().as_micros();
    if std::env::var("LEGIBLE_PROFILE").is_ok() {
        eprintln!(
            "batch-profile expand_us={expand_us} analyze_us={analyze_us} emit_us={emit_us} write_us={write_us}"
        );
    }
    if let Err(err) = write_result {
        return fail(err.to_string());
    }

    BatchResult {
        file: relative,
        status: "ok".into(),
        elapsed_us: program.elapsed_us,
        procedures: program.procedures.len(),
        reachable: program
            .procedures
            .iter()
            .filter(|node| node.reach != 0)
            .count(),
        diagnostics: program.diagnostics.len(),
        out: out_display,
        error: None,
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
