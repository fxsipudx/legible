use crate::model::{
    CopyEvent, Diagnostic, EvidenceLine, ExpandedSource, SourceFormat, SourceLine, Token, TokenKind,
};
use encoding_rs::{EUC_JP, SHIFT_JIS};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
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
    resolved: HashMap<String, Option<PathBuf>>,
    normalized: HashMap<(String, bool), Arc<CachedCopy>>,
    canonical: HashMap<PathBuf, String>,
    dirs: HashMap<PathBuf, Option<Arc<DirIndex>>>,
}

struct CachedCopy {
    _format: SourceFormat,
    lines: Arc<[SourceLine]>,
    evidence_lines: Option<Arc<[EvidenceLine]>>,
}

struct DirIndex {
    exact: HashSet<String>,
    lowercase: HashMap<String, Vec<String>>,
}

impl CopyCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn canonical_key(&self, path: &Path) -> String {
        if let Some(key) = self.inner.read().unwrap().canonical.get(path) {
            return key.clone();
        }
        let mut inner = self.inner.write().unwrap();
        inner
            .canonical
            .entry(path.to_path_buf())
            .or_insert_with(|| canonical_key_uncached(path))
            .clone()
    }

    fn dir_index(&self, dir: &Path) -> Option<Arc<DirIndex>> {
        if let Some(index) = self.inner.read().unwrap().dirs.get(dir) {
            return index.clone();
        }
        let mut inner = self.inner.write().unwrap();
        inner
            .dirs
            .entry(dir.to_path_buf())
            .or_insert_with(|| build_dir_index(dir).map(Arc::new))
            .clone()
    }
}

pub fn expand_source(
    input: &Path,
    extra_copy_paths: &[PathBuf],
    format_arg: &str,
) -> io::Result<ExpandedSource> {
    let cache = CopyCache::new();
    expand_source_with_options(input, extra_copy_paths, format_arg, &cache, true)
}

pub fn expand_source_with_cache(
    input: &Path,
    extra_copy_paths: &[PathBuf],
    format_arg: &str,
    copy_cache: &CopyCache,
) -> io::Result<ExpandedSource> {
    expand_source_with_options(input, extra_copy_paths, format_arg, copy_cache, true)
}

pub fn expand_source_with_options(
    input: &Path,
    extra_copy_paths: &[PathBuf],
    format_arg: &str,
    copy_cache: &CopyCache,
    include_evidence: bool,
) -> io::Result<ExpandedSource> {
    let read_started = Instant::now();
    let bytes = fs::read(input)?;
    let read_us = read_started.elapsed().as_micros();
    let byte_len = bytes.len();
    let encoding = detect_encoding(&bytes);
    let detected = match format_arg {
        "fixed" => SourceFormat::Fixed,
        "free" => SourceFormat::Free,
        _ => detect_format_with_encoding(&bytes, encoding),
    };
    let input_name = input.to_string_lossy().to_string();
    let normalize_started = Instant::now();
    let (lines, physical_lines, evidence_lines) =
        normalize_lines(&bytes, &input_name, detected, encoding, include_evidence);
    let normalize_us = normalize_started.elapsed().as_micros();
    let evidence_seen = if include_evidence {
        evidence_lines
            .iter()
            .map(|line| (line.file.clone(), line.line))
            .collect()
    } else {
        HashSet::new()
    };

    let mut state = ExpandState {
        extra_copy_paths,
        copy_cache: copy_cache.clone(),
        copies: Vec::new(),
        diagnostics: Vec::new(),
        stack: Vec::new(),
        evidence_lines,
        evidence_seen,
        include_evidence,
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
    include_evidence: bool,
}

impl<'a> ExpandState<'a> {
    fn resolve_copy_cached(&self, name: &str, parent_path: &Path) -> Option<PathBuf> {
        let parent_key = parent_path
            .parent()
            .map(|parent| self.copy_cache.canonical_key(parent))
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
        let value = resolve_copy(name, parent_path, self.extra_copy_paths, &self.copy_cache);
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
        include_evidence: bool,
    ) -> io::Result<Arc<CachedCopy>> {
        let key = self.copy_cache.canonical_key(path);
        let cache_key = (key, include_evidence);
        if let Some(value) = self
            .copy_cache
            .inner
            .read()
            .unwrap()
            .normalized
            .get(&cache_key)
            .cloned()
        {
            return Ok(value);
        }
        let bytes = fs::read(path)?;
        let copy_name = path.to_string_lossy().to_string();
        let encoding = detect_encoding(&bytes);
        let format = detect_format_with_encoding(&bytes, encoding);
        let (lines, _, evidence_lines) =
            normalize_lines(&bytes, &copy_name, format, encoding, include_evidence);
        let value = Arc::new(CachedCopy {
            _format: format,
            lines: Arc::from(lines),
            evidence_lines: include_evidence.then_some(Arc::from(evidence_lines)),
        });
        self.copy_cache
            .inner
            .write()
            .unwrap()
            .normalized
            .insert(cache_key, value.clone());
        Ok(value)
    }

    fn add_evidence(&mut self, lines: &Arc<[EvidenceLine]>) {
        if !self.include_evidence {
            return;
        }
        for line in lines.iter() {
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

        let parent_key = self.copy_cache.canonical_key(parent_path);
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
                                let key = self.copy_cache.canonical_key(&copy_path);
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
                                    origin_file: line.file.as_ref().to_string(),
                                    line: origin_line,
                                    status: status.into(),
                                    resolved_path: Some(copy_path.to_string_lossy().to_string()),
                                    depth,
                                });
                                if template {
                                    self.diagnostics.push(Diagnostic::warn(
                                        "template-copybook",
                                        line.file.as_ref(),
                                        origin_line,
                                        Some(copy.name.clone()),
                                        format!("COPY {} resolved to build template {}; @ substitutions remain unknown", copy.name, copy_path.display()),
                                    ));
                                }
                                if !cyclic {
                                    match self
                                        .normalized_copy_lines(&copy_path, self.include_evidence)
                                    {
                                        Ok(cached) => {
                                            if let Some(copy_evidence) = &cached.evidence_lines {
                                                self.add_evidence(copy_evidence);
                                            }
                                            if copy.replacements.is_empty() {
                                                self.expand_lines(
                                                    cached.lines.as_ref(),
                                                    &copy_path,
                                                    depth + 1,
                                                    out,
                                                );
                                            } else {
                                                let mut expanded = Vec::new();
                                                self.expand_lines(
                                                    cached.lines.as_ref(),
                                                    &copy_path,
                                                    depth + 1,
                                                    &mut expanded,
                                                );
                                                for expanded_line in &mut expanded {
                                                    expanded_line.text = apply_replacements(
                                                        &expanded_line.text,
                                                        &copy.replacements,
                                                    );
                                                }
                                                out.extend(expanded);
                                            }
                                        }
                                        Err(err) => {
                                            self.diagnostics.push(Diagnostic::warn(
                                                "copy-read-error",
                                                line.file.as_ref(),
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
                                    origin_file: line.file.as_ref().to_string(),
                                    line: origin_line,
                                    status: "unresolved".into(),
                                    resolved_path: None,
                                    depth,
                                });
                                self.diagnostics.push(Diagnostic::warn(
                                    "unresolved-copy",
                                    line.file.as_ref(),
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
                            line.file.as_ref(),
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
    replacements: Vec<CopyReplacement>,
}

struct CopyReplacement {
    old: String,
    new: String,
    identifier_boundary: bool,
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

fn parse_replacements(statement: &str) -> Vec<CopyReplacement> {
    let upper = statement.to_uppercase();
    let Some(pos) = upper.find("REPLACING") else {
        return Vec::new();
    };
    let text = &statement[pos + "REPLACING".len()..];
    let mut pairs = parse_delimited_pairs(text, "//");
    if pairs.is_empty() {
        pairs = parse_delimited_pairs(text, "==");
    }
    if !pairs.is_empty() {
        return pairs
            .into_iter()
            .map(|(old, new)| CopyReplacement {
                old,
                new,
                identifier_boundary: false,
            })
            .collect();
    }
    parse_undelimited_pairs(text)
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

struct ReplacementWord {
    text: String,
    quoted: bool,
}

fn replacement_words(input: &str) -> Vec<ReplacementWord> {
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
            out.push(ReplacementWord {
                text: input[start..i].to_string(),
                quoted: true,
            });
            if i < bytes.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            out.push(ReplacementWord {
                text: input[start..i].to_string(),
                quoted: false,
            });
        }
    }
    out
}

fn parse_undelimited_pairs(text: &str) -> Vec<CopyReplacement> {
    let mut words = replacement_words(text);
    for word in &mut words {
        while word.text.ends_with('.') || word.text.ends_with(',') {
            word.text.pop();
        }
    }
    words.retain(|word| !word.text.is_empty());
    if words.len() % 3 != 0 {
        return Vec::new();
    }
    let mut pairs = Vec::new();
    let mut i = 0;
    while i + 2 < words.len() {
        if !words[i + 1].text.eq_ignore_ascii_case("BY") {
            return Vec::new();
        }
        let old = &words[i];
        let new = &words[i + 2];
        if old.text.is_empty() || new.text.is_empty() {
            return Vec::new();
        }
        pairs.push(CopyReplacement {
            identifier_boundary: !old.quoted && is_cobol_identifier(&old.text),
            old: old.text.clone(),
            new: new.text.clone(),
        });
        i += 3;
    }
    pairs
}

fn is_cobol_identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn apply_replacements(text: &Arc<str>, replacements: &[CopyReplacement]) -> Arc<str> {
    let mut replaced: Option<String> = None;
    for replacement in replacements {
        let input = replaced.as_deref().unwrap_or(text.as_ref());
        let next = if replacement.identifier_boundary {
            replace_identifier_outside_literals(input, &replacement.old, &replacement.new)
        } else if input.contains(&replacement.old) {
            Some(input.replace(&replacement.old, &replacement.new))
        } else {
            None
        };
        if let Some(next) = next {
            replaced = Some(next);
        }
    }
    replaced.map(Arc::from).unwrap_or_else(|| text.clone())
}

fn replace_identifier_outside_literals(text: &str, old: &str, new: &str) -> Option<String> {
    if old.is_empty() || old.len() > text.len() {
        return None;
    }
    let bytes = text.as_bytes();
    let old = old.as_bytes();
    let mut out = Vec::with_capacity(text.len());
    let mut pos = 0usize;
    let mut quote = None;
    let mut changed = false;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if let Some(active_quote) = quote {
            out.push(byte);
            pos += 1;
            if byte == active_quote {
                if pos < bytes.len() && bytes[pos] == active_quote {
                    out.push(bytes[pos]);
                    pos += 1;
                } else {
                    quote = None;
                }
            }
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
            out.push(byte);
            pos += 1;
            continue;
        }
        if pos + old.len() <= bytes.len()
            && bytes[pos..pos + old.len()].eq_ignore_ascii_case(old)
            && pos
                .checked_sub(1)
                .is_none_or(|before| !is_identifier_byte(bytes[before]))
            && (pos + old.len() == bytes.len() || !is_identifier_byte(bytes[pos + old.len()]))
        {
            out.extend_from_slice(new.as_bytes());
            pos += old.len();
            changed = true;
        } else {
            out.push(byte);
            pos += 1;
        }
    }
    changed.then(|| String::from_utf8(out).expect("identifier replacement preserves UTF-8"))
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn resolve_copy(
    name: &str,
    parent_path: &Path,
    extra: &[PathBuf],
    copy_cache: &CopyCache,
) -> Option<PathBuf> {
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
        if !seen.insert(key) {
            continue;
        }
        let Some(index) = copy_cache.dir_index(&dir) else {
            continue;
        };
        if let Some(found) = find_in_index(&dir, &index, name) {
            return Some(found);
        }
    }
    None
}

fn build_dir_index(dir: &Path) -> Option<DirIndex> {
    let entries = fs::read_dir(dir).ok()?;
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    names.sort();
    names.dedup();
    let mut exact = HashSet::new();
    let mut lowercase: HashMap<String, Vec<String>> = HashMap::new();
    for name in names {
        lowercase
            .entry(name.to_lowercase())
            .or_default()
            .push(name.clone());
        exact.insert(name);
    }
    Some(DirIndex { exact, lowercase })
}

fn find_in_index(dir: &Path, index: &DirIndex, name: &str) -> Option<PathBuf> {
    if index.exact.contains(name) {
        return Some(dir.join(name));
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
        if index.exact.contains(candidate) {
            return Some(dir.join(candidate));
        }
    }

    let wanted = name.to_lowercase();
    index
        .lowercase
        .get(&wanted)
        .and_then(|names| names.first())
        .map(|file_name| dir.join(file_name))
}

fn canonical_key_uncached(path: &Path) -> String {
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

fn decode_source_bytes<'a>(bytes: &'a [u8], encoding: SourceEncoding) -> Cow<'a, str> {
    match encoding {
        SourceEncoding::Utf8 => String::from_utf8_lossy(bytes),
        SourceEncoding::EucJp => EUC_JP.decode(bytes).0,
        SourceEncoding::ShiftJis => SHIFT_JIS.decode(bytes).0,
    }
}

#[allow(dead_code)]
fn detect_format(bytes: &[u8]) -> SourceFormat {
    detect_format_with_encoding(bytes, detect_encoding(bytes))
}

fn detect_format_with_encoding(bytes: &[u8], encoding: SourceEncoding) -> SourceFormat {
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
        if line[leading..].starts_with(b"*>") {
            free_votes += 2;
        }
        if leading < 6 {
            let upper = decode_source_bytes(line, encoding).to_uppercase();
            let trimmed = upper.trim_start();
            if trimmed.starts_with("*>") && !line[leading..].starts_with(b"*>") {
                free_votes += 2;
            }
            if trimmed.starts_with("IDENTIFICATION DIVISION")
                || trimmed.starts_with("PROCEDURE DIVISION")
                || trimmed.starts_with("DATA DIVISION")
            {
                free_votes += 3;
            }
        }
    }
    if fixed_votes >= free_votes {
        SourceFormat::Fixed
    } else {
        SourceFormat::Free
    }
}

fn evidence_text(raw: &[u8], format: SourceFormat, encoding: SourceEncoding) -> String {
    let decoded = match format {
        SourceFormat::Fixed => {
            if raw.len() <= 7 || matches!(raw[6], b'*' | b'/' | b'D' | b'd') {
                return String::new();
            }
            decode_source_bytes(&raw[7..raw.len().min(72)], encoding)
        }
        SourceFormat::Free => {
            let decoded = decode_source_bytes(raw, encoding);
            if decoded.trim_start().starts_with("*>") {
                return String::new();
            }
            decoded
        }
    };
    let collapsed = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(160).collect()
}

fn normalize_lines(
    bytes: &[u8],
    file: &str,
    format: SourceFormat,
    encoding: SourceEncoding,
    include_evidence: bool,
) -> (Vec<SourceLine>, usize, Vec<EvidenceLine>) {
    let file_arc: Arc<str> = Arc::from(file);
    let mut lines: Vec<SourceLine> = Vec::new();
    let mut evidence_lines: Vec<EvidenceLine> = Vec::new();
    let mut physical = 0usize;
    for raw in bytes.split(|b| *b == b'\n') {
        physical += 1;
        let mut raw = raw;
        if raw.ends_with(b"\r") {
            raw = &raw[..raw.len() - 1];
        }
        if include_evidence {
            let evidence = evidence_text(raw, format, encoding);
            if !evidence.is_empty() {
                evidence_lines.push(EvidenceLine {
                    file: file.to_string(),
                    line: physical,
                    text: evidence,
                });
            }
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
        let text = lossy.trim_end();
        if text.trim().is_empty() {
            continue;
        }

        if indicator == b'-' && !lines.is_empty() {
            let continuation = text.trim_start();
            if let Some(previous) = lines.last_mut() {
                let mut merged = previous.text.as_ref().to_string();
                merged.push_str(continuation);
                previous.text = Arc::from(merged);
            }
        } else {
            lines.push(SourceLine {
                file: file_arc.clone(),
                line: physical,
                text: Arc::from(text),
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
        let text = line.text.as_ref();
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
