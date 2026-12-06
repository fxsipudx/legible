use legible::{batch, emit, index, parse, select, source};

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
