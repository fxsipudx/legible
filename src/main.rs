use legible::{batch, emit, index, java as javagen, parse, select, source};

use std::env;
use std::path::PathBuf;
use std::process;
use std::time::Instant;

fn usage() -> ! {
    eprintln!("usage:");
    eprintln!("  legible <program.cbl> [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--format text|jsonl] [--select QUERY]... [--evidence] [--out FILE]");
    eprintln!("  legible --batch DIR --out-dir DIR [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--format text|jsonl] [--jobs N]");
    eprintln!("  legible --index DIR --out-dir DIR [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--jobs N]");
    eprintln!("  legible --index-dir DIR --index-query QUERY [--index-query QUERY]... [--format text|jsonl] [--out FILE]");
    eprintln!("  legible translate <program.cbl> --to java --out-dir DIR [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--package PKG]");
    eprintln!("  legible translate --batch DIR --to java --out-dir DIR [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--jobs N]");
    eprintln!("  legible verify-java --dir DIR [--runs N] [--seed S] [--valid-only] [--standalone-candidate] [--javac PATH] [--java PATH]");
    process::exit(2);
}

fn main() {
    let mut input: Option<PathBuf> = None;
    let mut copy_paths = Vec::new();
    let mut source_format = "auto".to_string();
    let mut encoding = "auto".to_string();
    let mut format = "text".to_string();
    let mut selections = Vec::new();
    let mut evidence = false;
    let mut out: Option<PathBuf> = None;
    let mut batch_root: Option<PathBuf> = None;
    let mut index_root: Option<PathBuf> = None;
    let mut index_dir: Option<PathBuf> = None;
    let mut index_queries = Vec::new();
    let mut out_dir: Option<PathBuf> = None;
    let mut jobs = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4);

    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|arg| arg == "translate") {
        run_translate_cli(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "verify-java") {
        run_verify_java_cli(&args[1..]);
    }
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--copy-path" | "-C" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                copy_paths.push(PathBuf::from(&args[i]));
            }
            "--source-format" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                source_format = args[i].clone();
            }
            "--encoding" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                encoding = args[i].clone();
            }
            "--format" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                format = args[i].clone();
            }
            "--select" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                selections.push(args[i].clone());
            }
            "--evidence" => {
                evidence = true;
            }
            "--out" | "-o" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                out = Some(PathBuf::from(&args[i]));
            }
            "--batch" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                batch_root = Some(PathBuf::from(&args[i]));
            }
            "--index" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                index_root = Some(PathBuf::from(&args[i]));
            }
            "--index-dir" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                index_dir = Some(PathBuf::from(&args[i]));
            }
            "--index-query" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                index_queries.push(args[i].clone());
            }
            "--out-dir" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                out_dir = Some(PathBuf::from(&args[i]));
            }
            "--jobs" | "-j" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                jobs = args[i].parse().unwrap_or_else(|_| {
                    eprintln!("--jobs must be a positive integer");
                    process::exit(2);
                });
                if jobs == 0 {
                    eprintln!("--jobs must be a positive integer");
                    process::exit(2);
                }
            }
            "--help" | "-h" => usage(),
            flag if flag.starts_with('-') => {
                eprintln!("unknown option: {flag}");
                usage();
            }
            path => {
                if input.is_some() {
                    eprintln!("multiple input files supplied");
                    usage();
                }
                input = Some(PathBuf::from(path));
            }
        }
        i += 1;
    }

    if !matches!(source_format.as_str(), "auto" | "fixed" | "free") {
        eprintln!("--source-format must be auto, fixed, or free");
        process::exit(2);
    }
    if source::parse_encoding(&encoding).is_none() {
        eprintln!(
            "unknown --encoding value '{encoding}'; supported encodings: {}",
            source::supported_encodings()
        );
        process::exit(2);
    }
    if !matches!(format.as_str(), "text" | "jsonl") {
        eprintln!("--format must be text or jsonl");
        process::exit(2);
    }

    if evidence && selections.is_empty() {
        eprintln!("--evidence is only valid together with --select");
        process::exit(2);
    }

    if index_root.is_some() && batch_root.is_some() {
        eprintln!("--index cannot be combined with --batch");
        process::exit(2);
    }
    if index_dir.is_some() && (index_root.is_some() || batch_root.is_some()) {
        eprintln!("--index-dir cannot be combined with --index or --batch");
        process::exit(2);
    }

    if let Some(dir) = index_dir {
        if input.is_some() || !copy_paths.is_empty() || !selections.is_empty() || evidence {
            eprintln!("--index-dir cannot be combined with an input file, --copy-path, --select, or --evidence");
            process::exit(2);
        }
        if out_dir.is_some() {
            eprintln!("--out-dir is only valid with --batch or --index");
            process::exit(2);
        }
        if index_queries.is_empty() {
            eprintln!("--index-dir requires at least one --index-query");
            process::exit(2);
        }
        for query in &index_queries {
            if let Err(err) = index::validate_index_query(query) {
                eprintln!("legible: {err}");
                process::exit(2);
            }
        }
        match index::run_index_queries(&dir, &index_queries, &format) {
            Ok(rendered) => {
                if let Some(out) = out {
                    if let Err(err) = std::fs::write(&out, rendered) {
                        eprintln!("legible: {}: {err}", out.display());
                        process::exit(1);
                    }
                } else {
                    print!("{rendered}");
                }
                process::exit(0);
            }
            Err(err) => {
                eprintln!("legible: {err}");
                process::exit(1);
            }
        }
    } else if !index_queries.is_empty() {
        eprintln!("--index-query requires --index-dir");
        process::exit(2);
    }

    if let Some(root) = index_root {
        if input.is_some() || out.is_some() {
            eprintln!("--index cannot be combined with an input file or --out");
            process::exit(2);
        }
        if !selections.is_empty() {
            eprintln!("--select is currently only valid for single-file analysis");
            process::exit(2);
        }
        let Some(out_dir) = out_dir else {
            eprintln!("--index requires --out-dir");
            process::exit(2);
        };
        let options = index::IndexOptions {
            root: &root,
            out_dir: &out_dir,
            copy_paths: &copy_paths,
            source_format: &source_format,
            encoding: &encoding,
            jobs,
        };
        match index::run_index(&options) {
            Ok((_, errors, _)) => process::exit(if errors == 0 { 0 } else { 1 }),
            Err(err) => {
                eprintln!("legible: {err}");
                process::exit(1);
            }
        }
    }

    if let Some(root) = batch_root {
        if input.is_some() || out.is_some() {
            eprintln!("--batch cannot be combined with an input file or --out");
            process::exit(2);
        }
        if !selections.is_empty() {
            eprintln!("--select is currently only valid for single-file analysis");
            process::exit(2);
        }
        let Some(out_dir) = out_dir else {
            eprintln!("--batch requires --out-dir");
            process::exit(2);
        };
        let options = batch::BatchOptions {
            root: &root,
            out_dir: &out_dir,
            copy_paths: &copy_paths,
            source_format: &source_format,
            encoding: &encoding,
            format: &format,
            jobs,
        };
        match batch::run_batch(&options) {
            Ok((_, errors, _)) => process::exit(if errors == 0 { 0 } else { 1 }),
            Err(err) => {
                eprintln!("legible: {err}");
                process::exit(1);
            }
        }
    }

    if out_dir.is_some() {
        eprintln!("--out-dir is only valid with --batch or --index");
        process::exit(2);
    }
    let Some(input) = input else { usage() };
    let started = Instant::now();
    let expand_started = Instant::now();
    let copy_cache = source::CopyCache::new();
    let expanded = match source::expand_source_with_encoding(
        &input,
        &copy_paths,
        &source_format,
        &encoding,
        &copy_cache,
        evidence,
    ) {
        Ok(expanded) => expanded,
        Err(err) => {
            eprintln!("legible: {}: {err}", input.display());
            process::exit(1);
        }
    };
    let expand_us = expand_started.elapsed().as_micros();
    let analyze_started = Instant::now();
    let mut program = parse::analyze(expanded, input);
    let analyze_us = analyze_started.elapsed().as_micros();
    program.elapsed_us = started.elapsed().as_micros();
    if env::var("LEGIBLE_PROFILE").is_ok() {
        eprintln!(
            "profile expand_us={expand_us} analyze_us={analyze_us} total_us={}",
            program.elapsed_us
        );
    }

    let rendered = if !selections.is_empty() {
        let result = if format == "jsonl" {
            select::emit_jsonl_selections(&program, &selections, evidence)
        } else {
            select::emit_text_selections(&program, &selections, evidence)
        };
        match result {
            Ok(rendered) => rendered,
            Err(err) => {
                eprintln!("legible: {err}");
                process::exit(2);
            }
        }
    } else {
        match format.as_str() {
            "jsonl" => emit::emit_jsonl(&program),
            _ => emit::emit_text(&program),
        }
    };

    if let Some(out) = out {
        if let Err(err) = std::fs::write(&out, rendered) {
            eprintln!("legible: {}: {err}", out.display());
            process::exit(1);
        }
    } else {
        print!("{rendered}");
    }
}

fn run_translate_cli(args: &[String]) -> ! {
    let mut input: Option<PathBuf> = None;
    let mut batch_root: Option<PathBuf> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut copy_paths = Vec::new();
    let mut source_format = "auto".to_string();
    let mut encoding = "auto".to_string();
    let mut package: Option<String> = None;
    let mut to: Option<String> = None;
    let mut jobs = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4);
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--batch" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                batch_root = Some(PathBuf::from(&args[i]));
            }
            "--to" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                to = Some(args[i].clone());
            }
            "--out-dir" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                out_dir = Some(PathBuf::from(&args[i]));
            }
            "--copy-path" | "-C" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                copy_paths.push(PathBuf::from(&args[i]));
            }
            "--source-format" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                source_format = args[i].clone();
            }
            "--encoding" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                encoding = args[i].clone();
            }
            "--package" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                package = Some(args[i].clone());
            }
            "--jobs" | "-j" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                jobs = args[i].parse().unwrap_or_else(|_| {
                    eprintln!("--jobs must be a positive integer");
                    process::exit(2);
                });
                if jobs == 0 {
                    eprintln!("--jobs must be a positive integer");
                    process::exit(2);
                }
            }
            flag if flag.starts_with('-') => {
                eprintln!("unknown translate option: {flag}");
                process::exit(2);
            }
            path => {
                if input.is_some() {
                    eprintln!("multiple input files supplied");
                    process::exit(2);
                }
                input = Some(PathBuf::from(path));
            }
        }
        i += 1;
    }
    if to.as_deref() != Some("java") {
        eprintln!("translate requires --to java");
        process::exit(2);
    }
    if !matches!(source_format.as_str(), "auto" | "fixed" | "free") {
        eprintln!("--source-format must be auto, fixed, or free");
        process::exit(2);
    }
    if source::parse_encoding(&encoding).is_none() {
        eprintln!("unknown --encoding value '{encoding}'");
        process::exit(2);
    }
    let Some(out_dir) = out_dir else {
        eprintln!("translate requires --out-dir");
        process::exit(2);
    };
    if let Some(root) = batch_root {
        if input.is_some() || package.is_some() {
            eprintln!("translate --batch cannot be combined with an input file or --package");
            process::exit(2);
        }
        let options = javagen::BatchTranslateOptions {
            root: &root,
            out_dir: &out_dir,
            copy_paths: &copy_paths,
            source_format: &source_format,
            encoding: &encoding,
            jobs,
        };
        match javagen::run_translate_batch(&options) {
            Ok((_, errors, _)) => process::exit(if errors == 0 { 0 } else { 1 }),
            Err(err) => {
                eprintln!("legible: {err}");
                process::exit(1);
            }
        }
    }
    let Some(input) = input else {
        eprintln!("translate requires an input file or --batch");
        process::exit(2);
    };
    let started = Instant::now();
    let options = javagen::TranslateOptions {
        input: &input,
        out_dir: &out_dir,
        copy_paths: &copy_paths,
        source_format: &source_format,
        encoding: &encoding,
        package: package.as_deref(),
    };
    match javagen::translate_one(&options) {
        Ok(result) => {
            println!(
                "translate file={} status=ok program={} elapsed_us={} files={} unhandled={} wall_us={} out={}",
                input.display(),
                result.program_id,
                result.elapsed_us,
                result.files_written,
                result.unhandled,
                started.elapsed().as_micros(),
                result.out_dir.display()
            );
            process::exit(0);
        }
        Err(err) => {
            eprintln!("legible: {err}");
            process::exit(1);
        }
    }
}

fn run_verify_java_cli(args: &[String]) -> ! {
    let mut dir: Option<PathBuf> = None;
    let mut runs = 2000usize;
    let mut seed = 1u64;
    let mut standalone = false;
    let mut valid_only = false;
    let mut javac: Option<PathBuf> = None;
    let mut java: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                dir = Some(PathBuf::from(&args[i]));
            }
            "--runs" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                runs = args[i].parse().unwrap_or_else(|_| {
                    eprintln!("--runs must be a positive integer");
                    process::exit(2);
                });
            }
            "--seed" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                seed = args[i].parse().unwrap_or_else(|_| {
                    eprintln!("--seed must be an unsigned integer");
                    process::exit(2);
                });
            }
            "--standalone-candidate" => standalone = true,
            "--valid-only" => valid_only = true,
            "--javac" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                javac = Some(PathBuf::from(&args[i]));
            }
            "--java" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                java = Some(PathBuf::from(&args[i]));
            }
            flag => {
                eprintln!("unknown verify-java option: {flag}");
                process::exit(2);
            }
        }
        i += 1;
    }
    let Some(dir) = dir else {
        eprintln!("verify-java requires --dir");
        process::exit(2);
    };
    let dir = dir.canonicalize().unwrap_or(dir);
    if standalone {
        let candidate_path = dir.join("CandidateProgram.java");
        let candidate = match std::fs::read_to_string(&candidate_path) {
            Ok(candidate) => candidate,
            Err(err) => {
                eprintln!("verify-java: {}: {err}", candidate_path.display());
                process::exit(1);
            }
        };
        let stripped = strip_java_comments_and_strings(&candidate);
        if stripped.contains("Stage0Program") {
            eprintln!(
                "verify-java status=error standalone-candidate references Stage0Program; trivial delegation is forbidden"
            );
            process::exit(1);
        }
    }
    let mut sources = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "java")
                {
                    sources.push(path);
                }
            }
        }
        Err(err) => {
            eprintln!("verify-java: {}: {err}", dir.display());
            process::exit(1);
        }
    }
    sources.sort();
    if sources.is_empty() {
        eprintln!("verify-java: no .java sources in {}", dir.display());
        process::exit(1);
    }
    let javac = javac.unwrap_or_else(|| discover_tool("javac"));
    let java = java.unwrap_or_else(|| discover_tool("java"));
    let classes = dir.join("classes");
    if let Err(err) = std::fs::create_dir_all(&classes) {
        eprintln!("verify-java: {}: {err}", classes.display());
        process::exit(1);
    }
    let mut compile = process::Command::new(&javac);
    compile
        .arg("-J-XX:-UsePerfData")
        .arg("-d")
        .arg(&classes)
        .args(&sources)
        .current_dir(&dir);
    let compile_out = match compile.output() {
        Ok(output) => output,
        Err(err) => {
            eprintln!("verify-java: failed to execute {}: {err}", javac.display());
            process::exit(1);
        }
    };
    if !compile_out.status.success() {
        eprint!("{}", String::from_utf8_lossy(&compile_out.stderr));
        eprintln!("verify-java status=error phase=javac");
        process::exit(1);
    }
    let package = detect_java_package(&dir.join("EquivalenceHarness.java"));
    let main_class = package
        .as_ref()
        .map(|package| format!("{package}.EquivalenceHarness"))
        .unwrap_or_else(|| "EquivalenceHarness".to_string());
    let run_out = match process::Command::new(&java)
        .arg("-XX:-UsePerfData")
        .arg("-cp")
        .arg(&classes)
        .arg(main_class)
        .arg("--runs")
        .arg(runs.to_string())
        .arg("--seed")
        .arg(seed.to_string())
        .args(valid_only.then_some("--valid-only"))
        .current_dir(&dir)
        .output()
    {
        Ok(output) => output,
        Err(err) => {
            eprintln!("verify-java: failed to execute {}: {err}", java.display());
            process::exit(1);
        }
    };
    print!("{}", String::from_utf8_lossy(&run_out.stdout));
    eprint!("{}", String::from_utf8_lossy(&run_out.stderr));
    process::exit(run_out.status.code().unwrap_or(1));
}

fn discover_tool(name: &str) -> PathBuf {
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    PathBuf::from(format!("/opt/homebrew/opt/openjdk/bin/{name}"))
}

fn detect_java_package(path: &PathBuf) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let stripped = strip_java_comments_and_strings(&text);
    for line in stripped.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("package ") {
            return Some(rest.trim().trim_end_matches(';').to_string());
        }
    }
    None
}

fn strip_java_comments_and_strings(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut string = false;
    let mut character = false;
    while i < bytes.len() {
        let byte = bytes[i];
        let next = bytes.get(i + 1).copied();
        if line_comment {
            if byte == b'\n' {
                line_comment = false;
                out.push('\n');
            }
            i += 1;
            continue;
        }
        if block_comment {
            if byte == b'*' && next == Some(b'/') {
                block_comment = false;
                i += 2;
            } else {
                if byte == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if string {
            if byte == b'\\' {
                i += 2;
                continue;
            }
            if byte == b'"' {
                string = false;
            }
            i += 1;
            continue;
        }
        if character {
            if byte == b'\\' {
                i += 2;
                continue;
            }
            if byte == b'\'' {
                character = false;
            }
            i += 1;
            continue;
        }
        if byte == b'/' && next == Some(b'/') {
            line_comment = true;
            i += 2;
            continue;
        }
        if byte == b'/' && next == Some(b'*') {
            block_comment = true;
            i += 2;
            continue;
        }
        if byte == b'"' {
            string = true;
            i += 1;
            continue;
        }
        if byte == b'\'' {
            character = true;
            i += 1;
            continue;
        }
        out.push(byte as char);
        i += 1;
    }
    out
}
