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
    eprintln!("  legible translate <program.cbl> --to java --out-dir DIR [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--package PKG] [--black-box] [--javac PATH] [--jar PATH]");
    eprintln!("  legible translate --batch DIR --to java --out-dir DIR [--copy-path DIR]... [--source-format auto|fixed|free] [--encoding ENC] [--jobs N] [--black-box] [--javac PATH] [--jar PATH]");
    eprintln!("  legible verify-java --dir DIR [--runs N] [--seed S] [--valid-only] [--standalone-candidate] [--concise] [--timeout-ms MS] [--javac PATH] [--java PATH]");
    eprintln!("      contracts: [--sequence K] [--recorded FILE] [--domain FILE] [--boundary] [--search] [--callee TRANSLATED-DIR]... [--linkage NAME]");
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
    let mut black_box = false;
    let mut javac: Option<PathBuf> = None;
    let mut jar: Option<PathBuf> = None;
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
            "--black-box" => black_box = true,
            "--javac" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                javac = Some(PathBuf::from(&args[i]));
            }
            "--jar" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                jar = Some(PathBuf::from(&args[i]));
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
        eprintln!(
            "unknown --encoding value '{encoding}'; supported encodings: {}",
            source::supported_encodings()
        );
        process::exit(2);
    }
    if let Some(pkg) = &package {
        if !javagen::valid_package_name(pkg) {
            eprintln!("invalid --package value '{pkg}'");
            process::exit(2);
        }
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
            black_box,
            javac: javac.as_deref(),
            jar: jar.as_deref(),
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
        black_box,
        javac: javac.as_deref(),
        jar: jar.as_deref(),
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
    let mut concise = false;
    let mut timeout_ms: u64 = env::var("LEGIBLE_VERIFY_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|&ms| ms > 0)
        .unwrap_or(60_000);
    let mut javac: Option<PathBuf> = None;
    let mut java: Option<PathBuf> = None;
    // upstream contracts, passed through to the generated harness (see CONTRACTS_JAVA in java.rs)
    let mut harness_args: Vec<String> = Vec::new();
    let mut callee_dirs: Vec<PathBuf> = Vec::new();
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
                if runs == 0 {
                    eprintln!("--runs must be a positive integer");
                    process::exit(2);
                }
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
            "--sequence" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                if !args[i].parse::<usize>().is_ok_and(|k| k >= 1) {
                    eprintln!("--sequence must be a positive integer");
                    process::exit(2);
                }
                harness_args.extend(["--sequence".to_string(), args[i].clone()]);
            }
            "--recorded" | "--domain" => {
                let flag = args[i].clone();
                i += 1;
                if i >= args.len() {
                    usage();
                }
                // the harness runs in --dir, so hand it an absolute path
                let path = PathBuf::from(&args[i])
                    .canonicalize()
                    .unwrap_or_else(|err| {
                        eprintln!("verify-java: {flag} {}: {err}", args[i]);
                        process::exit(2);
                    });
                harness_args.extend([flag, path.display().to_string()]);
            }
            "--linkage" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                harness_args.extend(["--linkage".to_string(), args[i].clone()]);
            }
            "--boundary" | "--search" => harness_args.push(args[i].clone()),
            "--callee" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                callee_dirs.push(PathBuf::from(&args[i]));
            }
            "--standalone-candidate" => standalone = true,
            "--valid-only" => valid_only = true,
            "--concise" => concise = true,
            "--timeout-ms" => {
                i += 1;
                if i >= args.len() {
                    usage();
                }
                timeout_ms = args[i].parse().unwrap_or_else(|_| {
                    eprintln!("--timeout-ms must be a positive integer");
                    process::exit(2);
                });
                if timeout_ms == 0 {
                    eprintln!("--timeout-ms must be a positive integer");
                    process::exit(2);
                }
            }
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
            "--help" | "-h" => usage(),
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
    if standalone {
        let candidate_path = dir.join("CandidateProgram.java");
        if !candidate_path.is_file() {
            eprintln!("verify-java: {}: file not found", candidate_path.display());
            process::exit(1);
        }
        for source_path in &sources {
            let file_name = source_path
                .file_name()
                .map(|name| name.to_string_lossy())
                .unwrap_or_default();
            if matches!(
                file_name.as_ref(),
                "Stage0Program.java"
                    | "EquivalenceHarness.java"
                    | "CobolRuntime.java"
                    | "ProgramContract.java"
            ) {
                continue;
            }
            let candidate = match std::fs::read_to_string(source_path) {
                Ok(candidate) => candidate,
                Err(err) => {
                    eprintln!("verify-java: {}: {err}", source_path.display());
                    process::exit(1);
                }
            };
            let decoded = decode_java_unicode_escapes(&candidate);
            let stripped = strip_java_comments_and_strings(&decoded);
            if stripped.contains("Stage0Program") {
                eprintln!(
                    "verify-java status=error standalone-candidate references Stage0Program; trivial delegation is forbidden"
                );
                process::exit(1);
            }
        }
    }
    let javac = javac.unwrap_or_else(|| javagen::discover_java_tool("javac"));
    let java = java.unwrap_or_else(|| javagen::discover_java_tool("java"));
    let oracle = dir.join("oracle.jar");
    let has_oracle = oracle.is_file();
    concise = concise || has_oracle;
    let classes = dir.join("classes");
    if let Err(err) = std::fs::create_dir_all(&classes) {
        eprintln!("verify-java: {}: {err}", classes.display());
        process::exit(1);
    }
    if has_oracle {
        if let Err(err) = remove_stale_oracle_classes(&classes) {
            eprintln!("verify-java: {}: {err}", classes.display());
            process::exit(1);
        }
    }
    let mut callee_sources = Vec::new();
    for callee_dir in &callee_dirs {
        match prepare_callee(callee_dir, &dir) {
            Ok((source, spec)) => {
                callee_sources.push(source);
                harness_args.extend(["--callee".to_string(), spec]);
            }
            Err(err) => {
                eprintln!("verify-java: --callee {}: {err}", callee_dir.display());
                process::exit(1);
            }
        }
    }
    let mut compile = process::Command::new(&javac);
    compile.arg("-J-XX:-UsePerfData");
    if has_oracle {
        compile.arg("-cp").arg(&oracle);
    }
    compile
        .arg("-d")
        .arg(&classes)
        .args(&sources)
        .args(&callee_sources)
        .current_dir(&dir);
    let compile_out = match run_command_bounded(&mut compile, timeout_ms) {
        Ok(Some(output)) => output,
        Ok(None) => {
            println!("verify-java status=timeout phase=javac timeout_ms={timeout_ms}");
            process::exit(124);
        }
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
    let package = sources.iter().find_map(detect_java_package);
    let main_class = package
        .as_ref()
        .map(|package| format!("{package}.EquivalenceHarness"))
        .unwrap_or_else(|| "EquivalenceHarness".to_string());
    let separator = if cfg!(windows) { ";" } else { ":" };
    let class_path = if has_oracle {
        format!("{}{}{}", classes.display(), separator, oracle.display())
    } else {
        classes.display().to_string()
    };
    let mut run_cmd = process::Command::new(&java);
    run_cmd
        .arg("-XX:-UsePerfData")
        .arg("-cp")
        .arg(&class_path)
        .arg(main_class)
        .arg("--runs")
        .arg(runs.to_string())
        .arg("--seed")
        .arg(seed.to_string())
        .args(valid_only.then_some("--valid-only"))
        .args(&harness_args)
        .current_dir(&dir);
    let run_out = match run_command_bounded(&mut run_cmd, timeout_ms) {
        Ok(Some(output)) => output,
        Ok(None) => {
            println!("verify-java status=timeout phase=java timeout_ms={timeout_ms}");
            process::exit(124);
        }
        Err(err) => {
            eprintln!("verify-java: failed to execute {}: {err}", java.display());
            process::exit(1);
        }
    };
    let stdout = maybe_concise_verify_output(&String::from_utf8_lossy(&run_out.stdout), concise);
    let stderr = maybe_concise_verify_output(&String::from_utf8_lossy(&run_out.stderr), concise);
    print!("{stdout}");
    eprint!("{stderr}");
    process::exit(run_out.status.code().unwrap_or(1));
}

fn run_command_bounded(
    command: &mut process::Command,
    timeout_ms: u64,
) -> std::io::Result<Option<process::Output>> {
    use std::io::Read as _;
    use std::time::Duration;

    command
        .stdin(process::Stdio::null())
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let pid = child.id();
    let mut child_stdout = child.stdout.take();
    let mut child_stderr = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut reader) = child_stdout.take() {
            let _ = reader.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut reader) = child_stderr.take() {
            let _ = reader.read_to_end(&mut buf);
        }
        buf
    });

    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline {
            #[cfg(unix)]
            {
                let _ = process::Command::new("kill")
                    .args(["-KILL", &format!("-{pid}")])
                    .stdout(process::Stdio::null())
                    .stderr(process::Stdio::null())
                    .status();
            }
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(15));
    };

    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok(status.map(|status| process::Output {
        status,
        stdout,
        stderr,
    }))
}

/// Prepares a coupled callee from a `legible translate` output directory: its Stage0Program is
/// renamed to `LegibleCallee_<PROGRAM-ID>` and written under `<dir>/callees/`. Returns the source
/// path and the harness spec `TARGET=CLASS:NAME[,NAME...]` (USING names in CALL order).
fn prepare_callee(
    callee_dir: &std::path::Path,
    dir: &std::path::Path,
) -> Result<(PathBuf, String), String> {
    let manifest_path = callee_dir.join("manifest.json");
    let manifest = std::fs::read_to_string(&manifest_path)
        .map_err(|err| format!("{}: {err}", manifest_path.display()))?;
    let program_id = json_string_after(&manifest, "\"program_id\":")
        .ok_or_else(|| format!("{}: no program_id", manifest_path.display()))?;
    let params_start = manifest
        .find("\"linkage_params\":[")
        .ok_or_else(|| format!("{}: no linkage_params", manifest_path.display()))?;
    let params = &manifest[params_start..];
    let params = &params[..params.find(']').unwrap_or(params.len())];
    let mut names = Vec::new();
    let mut rest = params;
    while let Some(position) = rest.find("\"name\":") {
        rest = &rest[position + "\"name\":".len()..];
        names.extend(json_string_after(rest, ""));
    }
    if names.is_empty() {
        return Err(format!(
            "{}: callee has no USING parameters",
            manifest_path.display()
        ));
    }
    let class: String = format!(
        "LegibleCallee_{}",
        program_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
    );
    let stage0_path = callee_dir.join("Stage0Program.java");
    let stage0 = std::fs::read_to_string(&stage0_path)
        .map_err(|err| format!("{}: {err}", stage0_path.display()))?;
    const DECLARATION: &str = "public class Stage0Program implements ProgramContract";
    if !stage0.contains(DECLARATION) {
        return Err(format!(
            "{}: not a Stage-0 translation",
            stage0_path.display()
        ));
    }
    let renamed = stage0.replacen(
        DECLARATION,
        &format!("public class {class} implements ProgramContract"),
        1,
    );
    let out_dir = dir.join("callees");
    std::fs::create_dir_all(&out_dir).map_err(|err| format!("{}: {err}", out_dir.display()))?;
    let source = out_dir.join(format!("{class}.java"));
    std::fs::write(&source, renamed).map_err(|err| format!("{}: {err}", source.display()))?;
    Ok((source, format!("{program_id}={class}:{}", names.join(","))))
}

/// The JSON string value at the start of `text` after `key` (Legible's own compact manifest).
fn json_string_after(text: &str, key: &str) -> Option<String> {
    let start = if key.is_empty() {
        0
    } else {
        text.find(key)? + key.len()
    };
    let value = text[start..].strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    None
}

fn remove_stale_oracle_classes(dir: &std::path::Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            remove_stale_oracle_classes(&path)?;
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
        if file_name.starts_with("Stage0Program")
            || file_name.starts_with("EquivalenceHarness")
            || file_name.starts_with("DiskRunner")
        {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn maybe_concise_verify_output(output: &str, concise: bool) -> String {
    if !concise || !output.contains("verify-java status=mismatch") {
        return output.to_string();
    }
    let original_lines = output.lines().count();
    let mut rendered = Vec::new();
    if let Some(status) = output
        .lines()
        .find(|line| line.starts_with("verify-java status=mismatch"))
    {
        rendered.push(truncate_verify_line(status, 320));
    }
    if let Some(initial) = output
        .lines()
        .find_map(|line| line.strip_prefix("initial-linkage="))
    {
        let total_chars = initial.chars().count();
        let mut compact = initial.chars().take(160).collect::<String>();
        if total_chars > 160 {
            compact.push_str("...");
        }
        rendered.push(truncate_verify_line(
            &format!("initial-linkage={compact} len={total_chars}"),
            320,
        ));
    }
    let first_outcome_mismatch = output
        .lines()
        .find(|line| line.starts_with("error ") || line.starts_with("return-code "));
    if let Some(mismatch) = first_outcome_mismatch {
        rendered.push(truncate_verify_line(mismatch, 320));
    }
    let first_data_mismatch = output
        .lines()
        .find(|line| line.starts_with("linkage ") || line.starts_with("trace["));
    if let Some(mismatch) = first_data_mismatch {
        rendered.push(truncate_verify_line(mismatch, 320));
        if let Some(ascii) = ascii_preview_for_mismatch(mismatch) {
            rendered.push(truncate_verify_line(&ascii, 320));
        }
    }
    if rendered.len() < 6 && original_lines > rendered.len() {
        rendered.push(format!(
            "concise=true omitted-lines={}",
            original_lines.saturating_sub(rendered.len())
        ));
    }
    let mut out = rendered.into_iter().take(6).collect::<Vec<_>>().join("\n");
    out.push('\n');
    out
}

fn truncate_verify_line(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let mut out = line
        .chars()
        .take(max_chars.saturating_sub(3))
        .collect::<String>();
    out.push_str("...");
    out
}

fn ascii_preview_for_mismatch(line: &str) -> Option<String> {
    let mut parts = Vec::new();
    for label in ["stage=", "candidate="] {
        let Some(position) = line.find(label) else {
            continue;
        };
        let rest = &line[position + label.len()..];
        let token = rest.split_whitespace().next().unwrap_or("");
        let Some(bytes) = decode_hex_prefix(token) else {
            continue;
        };
        if bytes.len() < 4 {
            continue;
        }
        let printable = bytes
            .iter()
            .filter(|byte| matches!(byte, 0x20..=0x7e))
            .count();
        if printable == 0 {
            continue;
        }
        let preview = bytes
            .iter()
            .take(80)
            .map(|byte| {
                if matches!(byte, 0x20..=0x7e) {
                    *byte as char
                } else {
                    '.'
                }
            })
            .collect::<String>();
        let name = label.trim_end_matches('=');
        let suffix = if bytes.len() > 80 { "..." } else { "" };
        parts.push(format!("{name}='{preview}{suffix}'"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("ascii {}", parts.join(" ")))
    }
}

fn decode_hex_prefix(token: &str) -> Option<Vec<u8>> {
    let hex_len = token
        .bytes()
        .take_while(|byte| byte.is_ascii_hexdigit())
        .count();
    if hex_len < 2 || hex_len % 2 != 0 {
        return None;
    }
    let hex = &token[..hex_len];
    let mut out = Vec::with_capacity(hex_len / 2);
    for pair in hex.as_bytes().chunks_exact(2) {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        out.push(((high << 4) | low) as u8);
    }
    Some(out)
}

fn decode_java_unicode_escapes(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'u') {
            let mut u_end = i + 2;
            while bytes.get(u_end) == Some(&b'u') {
                u_end += 1;
            }
            if u_end + 4 <= bytes.len() {
                if let Ok(hex) = std::str::from_utf8(&bytes[u_end..u_end + 4]) {
                    if let Ok(code) = u32::from_str_radix(hex, 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                            i = u_end + 4;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = input[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    out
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
