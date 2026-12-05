use crate::model::{
    CopyEvent, Diagnostic, EvidenceLine, ExpandedSource, SourceFormat, SourceLine, Token, TokenKind,
};
use encoding_rs::{EUC_JP, SHIFT_JIS};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

#[derive(Clone, Default)]
pub struct CopyCache {
    inner: Arc<RwLock<CopyCacheInner>>,
}

#[derive(Default)]
struct CopyCacheInner {
    resolved: std::collections::HashMap<String, Option<PathBuf>>,
    normalized:
        std::collections::HashMap<String, (SourceFormat, Vec<SourceLine>, Vec<EvidenceLine>)>,
}

impl CopyCache {
    pub fn new() -> Self {
        Self::default()
    }
}

pub fn expand_source(
    input: &Path,
    extra_copy_paths: &[PathBuf],
    format_arg: &str,
) -> io::Result<ExpandedSource> {
    let cache = CopyCache::new();
    expand_source_with_cache(input, extra_copy_paths, format_arg, &cache)
}

pub fn expand_source_with_cache(
    input: &Path,
    extra_copy_paths: &[PathBuf],
    format_arg: &str,
    copy_cache: &CopyCache,
) -> io::Result<ExpandedSource> {
    let read_started = Instant::now();
    let bytes = fs::read(input)?;
    let read_us = read_started.elapsed().as_micros();
    let byte_len = bytes.len();
    let detected = match format_arg {
        "fixed" => SourceFormat::Fixed,
        "free" => SourceFormat::Free,
        _ => detect_format(&bytes),
    };
    let input_name = input.to_string_lossy().to_string();
    let normalize_started = Instant::now();
    let (lines, physical_lines, evidence_lines) = normalize_lines(&bytes, &input_name, detected);
    let normalize_us = normalize_started.elapsed().as_micros();
    let evidence_seen = evidence_lines
        .iter()
        .map(|line| (line.file.clone(), line.line))
        .collect();

    let mut state = ExpandState {
        extra_copy_paths,
        copy_cache: copy_cache.clone(),
        copies: Vec::new(),
        diagnostics: Vec::new(),
        stack: Vec::new(),
        evidence_lines,
        evidence_seen,
    };
    let mut out = Vec::new();
    let copy_expand_started = Instant::now();
    state.expand_lines(&lines, input, 0, &mut out);
    if std::env::var("LEGIBLE_PROFILE").is_ok() {
        eprintln!(
            "source-profile read_us={} normalize_us={} copy_expand_us={}",
            read_us,
            normalize_us,
            copy_expand_started.elapsed().as_micros()
        );
    }

    Ok(ExpandedSource {
        lines: out,
        evidence_lines: state.evidence_lines,
        copies: state.copies,
        diagnostics: state.diagnostics,
        source_format: detected,
        physical_lines,
        bytes: byte_len,
    })
}

struct ExpandState<'a> {
    extra_copy_paths: &'a [PathBuf],
    copy_cache: CopyCache,
    copies: Vec<CopyEvent>,
    diagnostics: Vec<Diagnostic>,
    stack: Vec<String>,
    evidence_lines: Vec<EvidenceLine>,
    evidence_seen: HashSet<(String, usize)>,
}

impl<'a> ExpandState<'a> {
    fn resolve_copy_cached(&self, name: &str, parent_path: &Path) -> Option<PathBuf> {
        let parent_key = parent_path
            .parent()
            .map(canonical_key)
            .unwrap_or_else(|| String::from("."));
        let key = format!("{}|{}", parent_key, name.to_lowercase());
        if let Some(value) = self
            .copy_cache
            .inner
            .read()
            .unwrap()
            .resolved
            .get(&key)
            .cloned()
        {
            return value;
        }
        let value = resolve_copy(name, parent_path, self.extra_copy_paths);
        self.copy_cache
            .inner
            .write()
            .unwrap()
            .resolved
            .insert(key, value.clone());
        value
    }

    fn normalized_copy_lines(
        &self,
        path: &Path,
    ) -> io::Result<(SourceFormat, Vec<SourceLine>, Vec<EvidenceLine>)> {
        let key = canonical_key(path);
        if let Some(value) = self
            .copy_cache
            .inner
            .read()
            .unwrap()
            .normalized
            .get(&key)
            .cloned()
        {
            return Ok(value);
        }
        let bytes = fs::read(path)?;
        let copy_name = path.to_string_lossy().to_string();
        let format = detect_format(&bytes);
        let (lines, _, evidence_lines) = normalize_lines(&bytes, &copy_name, format);
        let value = (format, lines, evidence_lines);
        self.copy_cache
            .inner
            .write()
            .unwrap()
            .normalized
            .insert(key, value.clone());
        Ok(value)
    }

    fn add_evidence(&mut self, lines: &[EvidenceLine]) {
        for line in lines {
            if self.evidence_seen.insert((line.file.clone(), line.line)) {
                self.evidence_lines.push(line.clone());
            }
        }
    }

    fn expand_lines(
        &mut self,
        lines: &[SourceLine],
        parent_path: &Path,
        depth: usize,
        out: &mut Vec<SourceLine>,
    ) {
        if depth > 32 {
            self.diagnostics.push(Diagnostic::warn(
                "copy-depth-limit",
                &parent_path.to_string_lossy(),
                0,
                None,
                "COPY expansion exceeded depth 32".to_string(),
            ));
            return;
        }

        let parent_key = canonical_key(parent_path);
        self.stack.push(parent_key);
        let mut i = 0;
        while i < lines.len() {
            let line = &lines[i];
            if starts_with_copy(&line.text) {
                let mut statement = line.text.trim().to_string();
                let origin_line = line.line;
                while !statement.trim_end().ends_with('.') && i + 1 < lines.len() {
                    i += 1;
                    statement.push(' ');
                    statement.push_str(lines[i].text.trim());
                }

                match parse_copy_statement(&statement) {
                    Some(copy) => {
                        let resolved = self.resolve_copy_cached(&copy.name, parent_path);
                        match resolved {
                            Some(copy_path) => {
                                let key = canonical_key(&copy_path);
                                let cyclic = self.stack.iter().any(|p| p == &key);
                                let template = copy_path
                                    .file_name()
                                    .map(|name| {
                                        name.to_string_lossy().to_lowercase().ends_with(".in")
                                    })
                                    .unwrap_or(false);
                                let status = if cyclic {
                                    "cycle"
                                } else if template {
                                    "resolved-template"
                                } else {
                                    "resolved"
                                };
                                self.copies.push(CopyEvent {
                                    name: copy.name.clone(),
                                    origin_file: line.file.clone(),
                                    line: origin_line,
                                    status: status.into(),
                                    resolved_path: Some(copy_path.to_string_lossy().to_string()),
                                    depth,
                                });
                                if template {
                                    self.diagnostics.push(Diagnostic::warn(
                                        "template-copybook",
                                        &line.file,
                                        origin_line,
                                        Some(copy.name.clone()),
                                        format!("COPY {} resolved to build template {}; @ substitutions remain unknown", copy.name, copy_path.display()),
                                    ));
                                }
                                if !cyclic {
                                    match self.normalized_copy_lines(&copy_path) {
                                        Ok((_format, copy_lines, copy_evidence)) => {
                                            self.add_evidence(&copy_evidence);
                                            let mut expanded = Vec::new();
                                            self.expand_lines(
                                                &copy_lines,
                                                &copy_path,
                                                depth + 1,
                                                &mut expanded,
                                            );
                                            if !copy.replacements.is_empty() {
                                                for expanded_line in &mut expanded {
                                                    for (old, new) in &copy.replacements {
                                                        expanded_line.text =
                                                            expanded_line.text.replace(old, new);
                                                    }
                                                }
                                            }
                                            out.extend(expanded);
                                        }
                                        Err(err) => {
                                            self.diagnostics.push(Diagnostic::warn(
                                                "copy-read-error",
                                                &line.file,
                                                origin_line,
                                                Some(copy.name.clone()),
                                                format!(
                                                    "could not read copybook {}: {err}",
                                                    copy_path.display()
                                                ),
                                            ));
                                        }
                                    }
                                }
                            }
                            None => {
                                self.copies.push(CopyEvent {
                                    name: copy.name.clone(),
                                    origin_file: line.file.clone(),
                                    line: origin_line,
                                    status: "unresolved".into(),
                                    resolved_path: None,
                                    depth,
                                });
                                self.diagnostics.push(Diagnostic::warn(
                                    "unresolved-copy",
                                    &line.file,
                                    origin_line,
                                    Some(copy.name.clone()),
                                    format!("COPY {} could not be resolved", copy.name),
                                ));
                            }
                        }
                    }
                    None => {
                        self.diagnostics.push(Diagnostic::warn(
                            "copy-parse-error",
                            &line.file,
                            origin_line,
                            None,
                            format!(
                                "could not parse COPY statement: {}",
                                compact(&statement, 120)
                            ),
                        ));
                        out.push(line.clone());
                    }
                }
            } else {
                out.push(line.clone());
            }
            i += 1;
        }
        self.stack.pop();
    }
}

struct CopyStatement {
    name: String,
    replacements: Vec<(String, String)>,
}

fn starts_with_copy(text: &str) -> bool {
    let trimmed = text.trim_start();
    if trimmed.len() == 4 {
        return trimmed.eq_ignore_ascii_case("COPY");
    }
    trimmed.len() > 4
        && trimmed.as_bytes()[..4].eq_ignore_ascii_case(b"COPY")
        && matches!(trimmed.as_bytes()[4], b' ' | b'\t')
}

fn parse_copy_statement(statement: &str) -> Option<CopyStatement> {
    let words = simple_words(statement);
    if words.len() < 2 || !words[0].eq_ignore_ascii_case("COPY") {
        return None;
    }
    let mut name = words[1].clone();
    while name.ends_with('.') {
        name.pop();
    }
    if name.is_empty() {
        return None;
    }
    Some(CopyStatement {
        name,
        replacements: parse_replacements(statement),
    })
}

fn simple_words(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            out.push(input[start..i].to_string());
            if i < bytes.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(input[start..i].to_string());
        }
    }
    out
}

fn parse_replacements(statement: &str) -> Vec<(String, String)> {
    let upper = statement.to_uppercase();
    let Some(pos) = upper.find("REPLACING") else {
        return Vec::new();
    };
    let text = &statement[pos + "REPLACING".len()..];
    let mut pairs = parse_delimited_pairs(text, "//");
    if pairs.is_empty() {
        pairs = parse_delimited_pairs(text, "==");
    }
    pairs
}

fn parse_delimited_pairs(text: &str, delim: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let mut rest = text;
    loop {
        let Some(a) = rest.find(delim) else { break };
        let after_a = &rest[a + delim.len()..];
        let Some(b) = after_a.find(delim) else { break };
        let old = &after_a[..b];
        let mut after_old = &after_a[b + delim.len()..];
        let ws_len = after_old.len() - after_old.trim_start().len();
        after_old = &after_old[ws_len..];
        if !after_old.to_uppercase().starts_with("BY") {
            break;
        }
        after_old = &after_old[2..];
        let ws_len = after_old.len() - after_old.trim_start().len();
        after_old = &after_old[ws_len..];
        if !after_old.starts_with(delim) {
            break;
        }
        let after_open = &after_old[delim.len()..];
        let Some(close) = after_open.find(delim) else {
            break;
        };
        let new = &after_open[..close];
        pairs.push((old.to_string(), new.to_string()));
        rest = &after_open[close + delim.len()..];
    }
    pairs
}

fn resolve_copy(name: &str, parent_path: &Path, extra: &[PathBuf]) -> Option<PathBuf> {
    let raw = Path::new(name);
    if raw.is_absolute() && raw.is_file() {
        return Some(raw.to_path_buf());
    }

    let mut dirs = Vec::new();
    dirs.extend(extra.iter().cloned());
    if let Some(parent) = parent_path.parent() {
        dirs.push(parent.join("copy"));
        if let Some(grandparent) = parent.parent() {
            dirs.push(grandparent.join("copy"));
        }
        dirs.push(parent.to_path_buf());
    }
    dirs.push(PathBuf::from("copy"));

    let mut seen = HashSet::new();
    for dir in dirs {
        let key = dir.to_string_lossy().to_string();
        if !seen.insert(key) || !dir.is_dir() {
            continue;
        }
        if let Some(found) = find_in_dir(&dir, name) {
            return Some(found);
        }
    }
    None
}

fn find_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }

    let mut candidates = vec![name.to_string()];
    let lower = name.to_lowercase();
    let upper = name.to_uppercase();
    if lower != name {
        candidates.push(lower);
    }
    if upper != name {
        candidates.push(upper);
    }
    if Path::new(name).extension().is_none() {
        for ext in ["", ".INC", ".inc", ".CPY", ".cpy", ".CBL", ".cbl"] {
            candidates.push(format!("{name}{ext}"));
            candidates.push(format!("{}{}", name.to_lowercase(), ext));
            candidates.push(format!("{}{}", name.to_uppercase(), ext));
        }
    }
    for suffix in [".in", ".IN"] {
        candidates.push(format!("{name}{suffix}"));
        candidates.push(format!("{}{}", name.to_lowercase(), suffix));
        candidates.push(format!("{}{}", name.to_uppercase(), suffix));
    }

    for candidate in &candidates {
        let path = dir.join(candidate);
        if path.is_file() {
            return Some(path);
        }
    }

    let wanted = name.to_lowercase();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().to_string();
            if file_name.to_lowercase() == wanted && entry.path().is_file() {
                return Some(entry.path());
            }
        }
    }
    None
}

fn canonical_key(path: &Path) -> String {
    path.canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_lowercase()
}

#[derive(Clone, Copy)]
enum SourceEncoding {
    Utf8,
    EucJp,
    ShiftJis,
}

fn detect_encoding(bytes: &[u8]) -> SourceEncoding {
    if std::str::from_utf8(bytes).is_ok() {
        return SourceEncoding::Utf8;
    }

    let mut euc_score = 0i32;
    let mut shift_score = 0i32;
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        let Some(next) = bytes.get(i + 1).copied() else {
            break;
        };
        if (0xA1..=0xDF).contains(&byte) && (0xA1..=0xFE).contains(&next) {
            euc_score += 2;
            i += 2;
            continue;
        }
        if (0x81..=0x9F).contains(&byte) && is_shift_jis_trail(next) {
            shift_score += 2;
            i += 2;
            continue;
        }
        if (0xE0..=0xFC).contains(&byte) && is_shift_jis_trail(next) {
            shift_score += 1;
            if next >= 0xA1 {
                euc_score += 1;
            }
            i += 2;
            continue;
        }
        i += 1;
    }

    if euc_score > shift_score {
        return SourceEncoding::EucJp;
    }
    if shift_score > euc_score {
        return SourceEncoding::ShiftJis;
    }

    let euc_replacements = replacement_count(&EUC_JP.decode(bytes).0);
    let shift_replacements = replacement_count(&SHIFT_JIS.decode(bytes).0);
    if euc_replacements < shift_replacements {
        SourceEncoding::EucJp
    } else {
        SourceEncoding::ShiftJis
    }
}

fn is_shift_jis_trail(byte: u8) -> bool {
    (0x40..=0x7E).contains(&byte) || (0x80..=0xFC).contains(&byte)
}

fn replacement_count(text: &str) -> usize {
    text.chars().filter(|ch| *ch == '\u{fffd}').count()
}

fn decode_source_bytes(bytes: &[u8], encoding: SourceEncoding) -> String {
    match encoding {
        SourceEncoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        SourceEncoding::EucJp => EUC_JP.decode(bytes).0.into_owned(),
        SourceEncoding::ShiftJis => SHIFT_JIS.decode(bytes).0.into_owned(),
    }
}

fn detect_format(bytes: &[u8]) -> SourceFormat {
    let encoding = detect_encoding(bytes);
    let mut fixed_votes = 0usize;
    let mut free_votes = 0usize;
    for raw in bytes.split(|b| *b == b'\n').take(250) {
        let line = if raw.ends_with(b"\r") {
            &raw[..raw.len().saturating_sub(1)]
        } else {
            raw
        };
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        if line.len() >= 7 {
            let sequenceish = line[..6].iter().all(|b| b.is_ascii_digit() || *b == b' ');
            if sequenceish && matches!(line[6], b'*' | b'/' | b'-') {
                fixed_votes += 3;
            } else if sequenceish && line[6] == b' ' {
                fixed_votes += 1;
            }
        }
        let leading = line.iter().take_while(|b| **b == b' ').count();
        let upper = decode_source_bytes(line, encoding).to_uppercase();
        let trimmed = upper.trim_start();
        if trimmed.starts_with("*>") {
            free_votes += 2;
        }
        if leading < 6
            && (trimmed.starts_with("IDENTIFICATION DIVISION")
                || trimmed.starts_with("PROCEDURE DIVISION")
                || trimmed.starts_with("DATA DIVISION"))
        {
            free_votes += 3;
        }
    }
    if fixed_votes >= free_votes {
        SourceFormat::Fixed
    } else {
        SourceFormat::Free
    }
}

fn evidence_text(raw: &[u8], format: SourceFormat, encoding: SourceEncoding) -> String {
    let decoded = decode_source_bytes(raw, encoding);
    let columns: String = match format {
        SourceFormat::Fixed => decoded.chars().skip(6).take(66).collect(),
        SourceFormat::Free => decoded,
    };
    let collapsed = columns.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(160).collect()
}

fn normalize_lines(
    bytes: &[u8],
    file: &str,
    format: SourceFormat,
) -> (Vec<SourceLine>, usize, Vec<EvidenceLine>) {
    let encoding = detect_encoding(bytes);
    let mut lines: Vec<SourceLine> = Vec::new();
    let mut evidence_lines: Vec<EvidenceLine> = Vec::new();
    let mut physical = 0usize;
    for raw in bytes.split(|b| *b == b'\n') {
        physical += 1;
        let mut raw = raw;
        if raw.ends_with(b"\r") {
            raw = &raw[..raw.len() - 1];
        }
        let evidence = evidence_text(raw, format, encoding);
        if !evidence.is_empty() {
            evidence_lines.push(EvidenceLine {
                file: file.to_string(),
                line: physical,
                text: evidence,
            });
        }
        let (content, indicator, base_col) = match format {
            SourceFormat::Fixed => {
                if raw.len() < 7 {
                    (&[][..], b' ', 8)
                } else {
                    let end = raw.len().min(72);
                    (&raw[7..end], raw[6], 8)
                }
            }
            SourceFormat::Free => (raw, b' ', 1),
        };

        if matches!(indicator, b'*' | b'/' | b'D' | b'd') {
            continue;
        }
        let lossy = decode_source_bytes(content, encoding);
        if format == SourceFormat::Free && lossy.trim_start().starts_with("*>") {
            continue;
        }
        let text = lossy.trim_end().to_string();
        if text.trim().is_empty() {
            continue;
        }

        if indicator == b'-' && !lines.is_empty() {
            let continuation = text.trim_start();
            if let Some(previous) = lines.last_mut() {
                previous.text.push_str(continuation);
            }
        } else {
            lines.push(SourceLine {
                file: file.to_string(),
                line: physical,
                text,
                base_col,
            });
        }
    }
    if bytes.ends_with(b"\n") {
        physical = physical.saturating_sub(1);
    }
    (lines, physical, evidence_lines)
}

pub fn tokenize(lines: &[SourceLine]) -> Vec<Token> {
    let mut tokens = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        let text = line.text.as_str();
        let mut pos = 0usize;
        let mut first = true;
        while pos < text.len() {
            let ch = text[pos..].chars().next().unwrap();
            if ch.is_whitespace() {
                pos += ch.len_utf8();
                continue;
            }
            let col = line.base_col + pos;
            if ch == '"' || ch == '\'' {
                let quote = ch;
                let mut value = String::new();
                pos += ch.len_utf8();
                while pos < text.len() {
                    let c = text[pos..].chars().next().unwrap();
                    if c == quote {
                        let next = pos + c.len_utf8();
                        if next < text.len() && text[next..].chars().next() == Some(quote) {
                            value.push(quote);
                            pos = next + c.len_utf8();
                            continue;
                        }
                        pos = next;
                        break;
                    }
                    value.push(c);
                    pos += c.len_utf8();
                }
                tokens.push(Token {
                    text: value,
                    kind: TokenKind::StringLit,
                    file: line.file.clone(),
                    line: line.line,
                    line_index,
                    col,
                    first_in_line: first,
                });
                first = false;
                continue;
            }

            if ch.is_alphanumeric() || ch == '_' {
                let start = pos;
                let mut has_alpha = false;
                while pos < text.len() {
                    let c = text[pos..].chars().next().unwrap();
                    if c.is_alphanumeric() || c == '_' || c == '-' {
                        has_alpha |= c.is_alphabetic() || c == '_' || c == '-';
                        pos += c.len_utf8();
                    } else {
                        break;
                    }
                }
                let word = text[start..pos].to_uppercase();
                let kind = if has_alpha {
                    TokenKind::Word
                } else {
                    TokenKind::Number
                };
                tokens.push(Token {
                    text: word,
                    kind,
                    file: line.file.clone(),
                    line: line.line,
                    line_index,
                    col,
                    first_in_line: first,
                });
                first = false;
                continue;
            }

            tokens.push(Token {
                text: ch.to_string(),
                kind: TokenKind::Punct,
                file: line.file.clone(),
                line: line.line,
                line_index,
                col,
                first_in_line: first,
            });
            first = false;
            pos += ch.len_utf8();
        }
    }
    tokens
}

fn compact(input: &str, max: usize) -> String {
    if input.len() <= max {
        input.to_string()
    } else {
        format!("{}...", &input[..max])
    }
}
