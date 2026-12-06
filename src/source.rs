use crate::ebcdic::{CP037, CP1027_SBCS, CP1047, CP290_SBCS, CP500};
use crate::model::{
    CopyEvent, Diagnostic, EvidenceLine, ExpandedSource, SourceFormat, SourceLine, Token,
    TokenKind, TokenStr,
};
use encoding_rs::{EUC_JP, SHIFT_JIS};
use std::borrow::Cow;
use std::cell::RefCell;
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
    normalized: HashMap<(String, bool, SourceEncoding), Arc<CachedCopy>>,
    expanded: HashMap<(String, bool, SourceEncoding), Arc<CopyExpansion>>,
    canonical: HashMap<PathBuf, String>,
    dirs: HashMap<PathBuf, Option<Arc<DirIndex>>>,
}

struct CachedCopy {
    _format: SourceFormat,
    lines: Arc<[SourceLine]>,
    line_tokens: Arc<[Option<Arc<[Token]>>]>,
    line_is_copy: Arc<[bool]>,
    evidence_lines: Option<Arc<[EvidenceLine]>>,
    diagnostics: Arc<[Diagnostic]>,
}

struct CopyExpansion {
    tokens: Arc<[Token]>,
    token_files: Arc<[(u32, Arc<str>)]>,
    lines: Option<Arc<[SourceLine]>>,
    expanded_line_count: usize,
    copies: Arc<[CopyEvent]>,
    diagnostics: Arc<[Diagnostic]>,
    evidence_lines: Arc<[EvidenceLine]>,
    dependencies: HashSet<String>,
    max_entry_depth: usize,
}

fn intern_file_id(file: &Arc<str>) -> u32 {
    static FILE_IDS: std::sync::OnceLock<RwLock<HashMap<Arc<str>, u32>>> =
        std::sync::OnceLock::new();
    let file_ids = FILE_IDS.get_or_init(|| RwLock::new(HashMap::new()));
    if let Some(id) = file_ids.read().unwrap().get(file.as_ref()) {
        return *id;
    }
    let mut file_ids = file_ids.write().unwrap();
    let next_id = file_ids.len() as u32;
    *file_ids.entry(file.clone()).or_insert(next_id)
}

#[derive(Default)]
struct TokenInterner {
    seen: HashMap<u64, Vec<TokenStr>>,
}

impl TokenInterner {
    fn intern(&mut self, value: &str) -> TokenStr {
        let hash = token_hash(value);
        if let Some(bucket) = self.seen.get(&hash) {
            if let Some(value) = bucket.iter().find(|item| item.as_str() == value) {
                return *value;
            }
        }
        let value = intern_token_str(value);
        self.seen.entry(hash).or_default().push(value);
        value
    }
}

pub(crate) fn intern_token_str(value: &str) -> TokenStr {
    static INTERNED: std::sync::OnceLock<RwLock<HashMap<u64, Vec<&'static str>>>> =
        std::sync::OnceLock::new();
    let interned = INTERNED.get_or_init(|| RwLock::new(HashMap::new()));
    let hash = token_hash(value);
    if let Some(bucket) = interned.read().unwrap().get(&hash) {
        if let Some(value) = bucket.iter().copied().find(|item| *item == value) {
            return TokenStr::from(value);
        }
    }
    let mut interned = interned.write().unwrap();
    let bucket = interned.entry(hash).or_default();
    if let Some(value) = bucket.iter().copied().find(|item| *item == value) {
        return TokenStr::from(value);
    }
    let value: &'static str = Box::leak(value.to_string().into_boxed_str());
    bucket.push(value);
    TokenStr::from(value)
}

pub(crate) fn intern_token_str_cached(value: &str) -> TokenStr {
    thread_local! {
        static TOKEN_MEMO: RefCell<HashMap<u64, Vec<TokenStr>>> = RefCell::new(HashMap::new());
    }
    let hash = token_hash(value);
    if let Some(value) = TOKEN_MEMO.with(|memo| {
        memo.borrow()
            .get(&hash)
            .and_then(|bucket| bucket.iter().copied().find(|item| item.as_str() == value))
    }) {
        return value;
    }
    let value = intern_token_str(value);
    TOKEN_MEMO.with(|memo| {
        memo.borrow_mut().entry(hash).or_default().push(value);
    });
    value
}

fn token_hash(value: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[derive(Clone, Copy)]
struct LineSet<'a> {
    lines: &'a [SourceLine],
    line_tokens: Option<&'a [Option<Arc<[Token]>>]>,
    line_is_copy: Option<&'a [bool]>,
}

impl<'a> LineSet<'a> {
    fn plain(lines: &'a [SourceLine]) -> Self {
        Self {
            lines,
            line_tokens: None,
            line_is_copy: None,
        }
    }

    fn cached(copy: &'a CachedCopy) -> Self {
        Self {
            lines: copy.lines.as_ref(),
            line_tokens: Some(copy.line_tokens.as_ref()),
            line_is_copy: Some(copy.line_is_copy.as_ref()),
        }
    }
}

#[derive(Default)]
struct NormalizedCopyMemoEntry {
    with_evidence: Option<Arc<CachedCopy>>,
    without_evidence: Option<Arc<CachedCopy>>,
}

thread_local! {
    static NORMALIZED_COPY_MEMO: RefCell<HashMap<(PathBuf, SourceEncoding), NormalizedCopyMemoEntry>> =
        RefCell::new(HashMap::new());
}

struct ExpansionOut {
    lines: Vec<SourceLine>,
    expanded_line_count: usize,
    tokens: Vec<Token>,
    token_files: HashMap<u32, Arc<str>>,
    interner: TokenInterner,
    collect_lines: bool,
    collect_tokens: bool,
}

impl ExpansionOut {
    fn new(collect_lines: bool) -> Self {
        Self {
            lines: Vec::new(),
            expanded_line_count: 0,
            tokens: Vec::new(),
            token_files: HashMap::new(),
            interner: TokenInterner::default(),
            collect_lines,
            collect_tokens: true,
        }
    }

    fn lines_only() -> Self {
        Self {
            lines: Vec::new(),
            expanded_line_count: 0,
            tokens: Vec::new(),
            token_files: HashMap::new(),
            interner: TokenInterner::default(),
            collect_lines: true,
            collect_tokens: false,
        }
    }

    fn file_id(&mut self, file: &Arc<str>) -> u32 {
        let id = intern_file_id(file);
        self.token_files.entry(id).or_insert_with(|| file.clone());
        id
    }

    fn push_line(&mut self, line: &SourceLine, cached_tokens: Option<&[Token]>, file_id: u32) {
        if self.collect_tokens {
            if let Some(cached_tokens) = cached_tokens {
                self.tokens.extend_from_slice(cached_tokens);
            } else {
                tokenize_line_into(line, file_id, &mut self.tokens, &mut self.interner);
            }
        }
        self.expanded_line_count += 1;
        if self.collect_lines {
            self.lines.push(line.clone());
        }
    }

    fn push_lines(&mut self, lines: Vec<SourceLine>) {
        for line in &lines {
            let file_id = self.file_id(&line.file);
            self.push_line(line, None, file_id);
        }
    }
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
    expand_source_with_encoding(
        input,
        extra_copy_paths,
        format_arg,
        "auto",
        copy_cache,
        include_evidence,
    )
}

pub fn expand_source_with_encoding(
    input: &Path,
    extra_copy_paths: &[PathBuf],
    format_arg: &str,
    encoding_arg: &str,
    copy_cache: &CopyCache,
    include_evidence: bool,
) -> io::Result<ExpandedSource> {
    let Some(requested_encoding) = parse_encoding(encoding_arg) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "unknown encoding '{encoding_arg}'; supported encodings: {}",
                supported_encodings()
            ),
        ));
    };
    let read_started = Instant::now();
    let bytes = fs::read(input)?;
    let read_us = read_started.elapsed().as_micros();
    let byte_len = bytes.len();
    let encoding = if requested_encoding == SourceEncoding::Auto {
        detect_encoding(&bytes)
    } else {
        requested_encoding
    };
    let detected = match format_arg {
        "fixed" => SourceFormat::Fixed,
        "free" => SourceFormat::Free,
        _ => detect_format_with_encoding(&bytes, encoding),
    };
    let input_name = input.to_string_lossy().to_string();
    let normalize_started = Instant::now();
    let (lines, physical_lines, evidence_lines, normalization_diagnostics) =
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
        diagnostics: normalization_diagnostics,
        stack: Vec::new(),
        evidence_lines,
        evidence_seen,
        include_evidence,
        encoding: requested_encoding,
    };
    let mut out = ExpansionOut::new(include_evidence);
    let copy_expand_started = Instant::now();
    state.expand_lines(LineSet::plain(&lines), input, 0, &mut out, true);
    if std::env::var("LEGIBLE_PROFILE").is_ok() {
        let shared_tokens = out.tokens.iter().filter(|_| true).count();
        eprintln!(
            "source-profile read_us={} normalize_us={} copy_expand_us={} lines={} tokens={} shared_tokens={}",
            read_us,
            normalize_us,
            copy_expand_started.elapsed().as_micros(),
            out.expanded_line_count,
            out.tokens.len(),
            shared_tokens
        );
    }

    let tokens = coalesce_numeric_literals(&out.tokens);
    Ok(ExpandedSource {
        lines: out.lines,
        expanded_line_count: out.expanded_line_count,
        tokens,
        token_files: out.token_files,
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
    encoding: SourceEncoding,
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
        let memo_key = (path.to_path_buf(), self.encoding);
        if let Some(value) = NORMALIZED_COPY_MEMO.with(|memo| {
            memo.borrow().get(&memo_key).and_then(|entry| {
                if include_evidence {
                    entry.with_evidence.as_ref()
                } else {
                    entry.without_evidence.as_ref()
                }
                .cloned()
            })
        }) {
            return Ok(value);
        }
        let key = self.copy_cache.canonical_key(path);
        let cache_key = (key, include_evidence, self.encoding);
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
        let encoding = if self.encoding == SourceEncoding::Auto {
            detect_encoding(&bytes)
        } else {
            self.encoding
        };
        let format = detect_format_with_encoding(&bytes, encoding);
        let (lines, _, evidence_lines, diagnostics) =
            normalize_lines(&bytes, &copy_name, format, encoding, include_evidence);
        let mut interner = TokenInterner::default();
        let cached_file_id = lines
            .first()
            .map(|line| intern_file_id(&line.file))
            .unwrap_or(0);
        let line_is_copy = lines
            .iter()
            .map(|line| starts_with_copy(&line.text))
            .collect::<Vec<_>>();
        let line_tokens = lines
            .iter()
            .zip(line_is_copy.iter())
            .map(|(line, is_copy)| {
                if *is_copy {
                    None
                } else {
                    Some(tokenize_line_cached(line, cached_file_id, &mut interner))
                }
            })
            .collect::<Vec<_>>();
        let value = Arc::new(CachedCopy {
            _format: format,
            lines: Arc::from(lines),
            line_tokens: Arc::from(line_tokens),
            line_is_copy: Arc::from(line_is_copy),
            evidence_lines: include_evidence.then_some(Arc::from(evidence_lines)),
            diagnostics: Arc::from(diagnostics),
        });
        self.copy_cache
            .inner
            .write()
            .unwrap()
            .normalized
            .insert(cache_key.clone(), value.clone());
        NORMALIZED_COPY_MEMO.with(|memo| {
            let mut memo = memo.borrow_mut();
            let entry = memo.entry(memo_key).or_default();
            if include_evidence {
                entry.with_evidence = Some(value.clone());
            } else {
                entry.without_evidence = Some(value.clone());
            }
        });
        Ok(value)
    }

    fn expanded_copy(
        &self,
        copy_path: &Path,
        copy_key: &str,
        cached: &Arc<CachedCopy>,
        include_evidence: bool,
    ) -> Arc<CopyExpansion> {
        let cache_key = (copy_key.to_string(), include_evidence, self.encoding);
        if let Some(value) = self
            .copy_cache
            .inner
            .read()
            .unwrap()
            .expanded
            .get(&cache_key)
            .cloned()
        {
            return value;
        }

        let mut state = ExpandState {
            extra_copy_paths: self.extra_copy_paths,
            copy_cache: self.copy_cache.clone(),
            copies: Vec::new(),
            diagnostics: Vec::new(),
            stack: Vec::new(),
            evidence_lines: Vec::new(),
            evidence_seen: HashSet::new(),
            include_evidence,
            encoding: self.encoding,
        };
        state.add_copy_diagnostics(copy_path, cached);
        let mut out = ExpansionOut::new(include_evidence);
        state.expand_lines(LineSet::cached(cached), copy_path, 0, &mut out, true);

        let mut dependencies = HashSet::new();
        dependencies.insert(copy_key.to_string());
        let mut max_entry_depth = 0usize;
        for copy in &state.copies {
            if let Some(path) = &copy.resolved_path {
                dependencies.insert(self.copy_cache.canonical_key(Path::new(path)));
            }
            if matches!(copy.status.as_str(), "resolved" | "resolved-template") {
                max_entry_depth = max_entry_depth.max(copy.depth + 1);
            }
        }

        let value = Arc::new(CopyExpansion {
            tokens: Arc::from(out.tokens),
            token_files: Arc::from(
                out.token_files
                    .iter()
                    .map(|(id, file)| (*id, file.clone()))
                    .collect::<Vec<_>>(),
            ),
            lines: include_evidence.then_some(Arc::from(out.lines)),
            expanded_line_count: out.expanded_line_count,
            copies: Arc::from(state.copies),
            diagnostics: Arc::from(state.diagnostics),
            evidence_lines: Arc::from(state.evidence_lines),
            dependencies,
            max_entry_depth,
        });
        self.copy_cache
            .inner
            .write()
            .unwrap()
            .expanded
            .insert(cache_key, value.clone());
        value
    }

    fn replay_expanded_copy(
        &mut self,
        expansion: &CopyExpansion,
        root_entry_depth: usize,
        out: &mut ExpansionOut,
    ) {
        for (id, file) in expansion.token_files.iter() {
            out.token_files.entry(*id).or_insert_with(|| file.clone());
        }
        out.tokens.extend_from_slice(&expansion.tokens);
        out.expanded_line_count += expansion.expanded_line_count;
        if out.collect_lines {
            if let Some(lines) = &expansion.lines {
                out.lines.extend(lines.iter().cloned());
            }
        }
        for copy in expansion.copies.iter() {
            let mut copy = copy.clone();
            copy.depth += root_entry_depth;
            self.copies.push(copy);
        }
        for diagnostic in expansion.diagnostics.iter() {
            self.push_diagnostic_once(diagnostic.clone());
        }
        self.add_evidence(&expansion.evidence_lines);
    }

    fn push_diagnostic_once(&mut self, diagnostic: Diagnostic) {
        if !self.diagnostics.iter().any(|existing| {
            existing.severity == diagnostic.severity
                && existing.kind == diagnostic.kind
                && existing.file == diagnostic.file
                && existing.line == diagnostic.line
                && existing.target == diagnostic.target
                && existing.message == diagnostic.message
        }) {
            self.diagnostics.push(diagnostic);
        }
    }

    fn add_copy_diagnostics(&mut self, _copy_path: &Path, cached: &Arc<CachedCopy>) {
        for diagnostic in cached.diagnostics.iter() {
            self.push_diagnostic_once(diagnostic.clone());
        }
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
        input_lines: LineSet<'_>,
        parent_path: &Path,
        depth: usize,
        out: &mut ExpansionOut,
        allow_cached_tokens: bool,
    ) {
        let lines = input_lines.lines;
        let file_id = lines
            .first()
            .map(|line| out.file_id(&line.file))
            .unwrap_or(0);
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
            let is_copy_line = input_lines
                .line_is_copy
                .and_then(|flags| flags.get(i).copied())
                .unwrap_or_else(|| starts_with_copy(&line.text));
            let exec_include = scan_exec_sql_include(lines, i);
            if is_copy_line || exec_include.is_some() {
                let mut statement = line.text.trim().to_string();
                let origin_line = line.line;
                let is_exec_include = if let Some((name, end_index)) = exec_include {
                    i = end_index;
                    statement = format!("COPY {name}.");
                    true
                } else {
                    false
                };
                if !is_exec_include {
                    while !statement.trim_end().ends_with('.') && i + 1 < lines.len() {
                        i += 1;
                        statement.push(' ');
                        statement.push_str(lines[i].text.trim());
                    }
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
                                                let root_entry_depth = depth + 1;
                                                let expansion = self.expanded_copy(
                                                    &copy_path,
                                                    &key,
                                                    &cached,
                                                    self.include_evidence,
                                                );
                                                let context_cycle = self.stack.iter().any(|path| {
                                                    expansion.dependencies.contains(path)
                                                });
                                                if !context_cycle
                                                    && root_entry_depth + expansion.max_entry_depth
                                                        <= 32
                                                {
                                                    self.replay_expanded_copy(
                                                        &expansion,
                                                        root_entry_depth,
                                                        out,
                                                    );
                                                } else {
                                                    self.add_copy_diagnostics(&copy_path, &cached);
                                                    self.expand_lines(
                                                        LineSet::cached(&cached),
                                                        &copy_path,
                                                        root_entry_depth,
                                                        out,
                                                        allow_cached_tokens,
                                                    );
                                                }
                                            } else {
                                                self.add_copy_diagnostics(&copy_path, &cached);
                                                let mut expanded = ExpansionOut::lines_only();
                                                self.expand_lines(
                                                    LineSet::cached(&cached),
                                                    &copy_path,
                                                    depth + 1,
                                                    &mut expanded,
                                                    false,
                                                );
                                                for expanded_line in &mut expanded.lines {
                                                    expanded_line.text = apply_replacements(
                                                        &expanded_line.text,
                                                        &copy.replacements,
                                                    );
                                                }
                                                out.push_lines(expanded.lines);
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
                                if !(is_exec_include && copy.name == "SQLCA") {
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
                        out.push_line(line, None, file_id);
                    }
                }
            } else {
                let cached_tokens = if allow_cached_tokens {
                    input_lines
                        .line_tokens
                        .and_then(|tokens| tokens.get(i))
                        .and_then(Option::as_deref)
                } else {
                    None
                };
                out.push_line(line, cached_tokens, file_id);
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
    if text.is_ascii() {
        let bytes = text.as_bytes();
        let mut pos = 0usize;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let trimmed = &bytes[pos..];
        if trimmed.len() == 4 {
            return trimmed.eq_ignore_ascii_case(b"COPY");
        }
        return trimmed.len() > 4
            && trimmed[..4].eq_ignore_ascii_case(b"COPY")
            && matches!(trimmed[4], b' ' | b'\t');
    }
    let trimmed = text.trim_start();
    if trimmed.len() == 4 {
        return trimmed.eq_ignore_ascii_case("COPY");
    }
    trimmed.len() > 4
        && trimmed.as_bytes()[..4].eq_ignore_ascii_case(b"COPY")
        && matches!(trimmed.as_bytes()[4], b' ' | b'\t')
}

fn scan_exec_sql_include(lines: &[SourceLine], start: usize) -> Option<(String, usize)> {
    let first = lines.get(start)?;
    let first_upper = first.text.trim_start().to_ascii_uppercase();
    if !first_upper.starts_with("EXEC") {
        return None;
    }
    let mut statement = first.text.trim().to_string();
    let mut end = start;
    while !statement.to_ascii_uppercase().contains("END-EXEC") && end + 1 < lines.len() {
        end += 1;
        statement.push(' ');
        statement.push_str(lines[end].text.trim());
    }
    if !statement.to_ascii_uppercase().contains("END-EXEC") {
        return None;
    }
    let words = simple_words(&statement)
        .into_iter()
        .map(|word| {
            word.trim_matches(|ch: char| matches!(ch, '.' | ',' | '(' | ')'))
                .to_ascii_uppercase()
        })
        .collect::<Vec<_>>();
    if words.len() >= 4
        && words[0] == "EXEC"
        && words[1] == "SQL"
        && words[2] == "INCLUDE"
        && !words[3].is_empty()
    {
        Some((words[3].clone(), end))
    } else {
        None
    }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceEncoding {
    Auto,
    Utf8,
    EucJp,
    ShiftJis,
    Cp037,
    Cp1047,
    Cp500,
    Cp930,
    Cp939,
}

impl SourceEncoding {
    fn is_ebcdic(self) -> bool {
        matches!(
            self,
            SourceEncoding::Cp037
                | SourceEncoding::Cp1047
                | SourceEncoding::Cp500
                | SourceEncoding::Cp930
                | SourceEncoding::Cp939
        )
    }

    fn is_host_dbcs(self) -> bool {
        matches!(self, SourceEncoding::Cp930 | SourceEncoding::Cp939)
    }

    fn ebcdic_table(self) -> Option<&'static [u16; 256]> {
        match self {
            SourceEncoding::Cp037 => Some(&CP037),
            SourceEncoding::Cp1047 => Some(&CP1047),
            SourceEncoding::Cp500 => Some(&CP500),
            SourceEncoding::Cp930 => Some(&CP290_SBCS),
            SourceEncoding::Cp939 => Some(&CP1027_SBCS),
            _ => None,
        }
    }
}

pub fn parse_encoding(value: &str) -> Option<SourceEncoding> {
    let normalized = value
        .to_ascii_lowercase()
        .chars()
        .filter(|ch| !matches!(ch, '-' | '_'))
        .collect::<String>();
    Some(match normalized.as_str() {
        "auto" => SourceEncoding::Auto,
        "utf8" => SourceEncoding::Utf8,
        "eucjp" => SourceEncoding::EucJp,
        "shiftjis" | "sjis" | "cp932" => SourceEncoding::ShiftJis,
        "cp037" | "ibm037" | "ebcdicus" => SourceEncoding::Cp037,
        "cp1047" | "ibm1047" => SourceEncoding::Cp1047,
        "cp500" | "ibm500" => SourceEncoding::Cp500,
        "cp930" | "ibm930" => SourceEncoding::Cp930,
        "cp939" | "ibm939" => SourceEncoding::Cp939,
        _ => return None,
    })
}

pub fn supported_encodings() -> &'static str {
    "auto, utf8, eucjp, shiftjis (sjis, cp932), cp037 (ibm037, ebcdicus), cp1047 (ibm1047), cp500 (ibm500), cp930 (ibm930), cp939 (ibm939)"
}

fn detect_encoding(bytes: &[u8]) -> SourceEncoding {
    if std::str::from_utf8(bytes).is_ok() {
        return SourceEncoding::Utf8;
    }
    if looks_like_ebcdic(bytes) {
        return SourceEncoding::Cp037;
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

fn looks_like_ebcdic(bytes: &[u8]) -> bool {
    const IDENTIFICATION: [u8; 14] = [
        0xC9, 0xC4, 0xC5, 0xD5, 0xE3, 0xC9, 0xC6, 0xC9, 0xC3, 0xC1, 0xE3, 0xC9, 0xD6, 0xD5,
    ];
    const PROCEDURE: [u8; 9] = [0xD7, 0xD9, 0xD6, 0xC3, 0xC5, 0xC4, 0xE4, 0xD9, 0xC5];
    if bytes.is_empty() {
        return false;
    }
    let spaces = bytes.iter().filter(|byte| **byte == 0x40).count();
    if spaces * 5 < bytes.len() {
        return false;
    }
    bytes
        .windows(IDENTIFICATION.len())
        .any(|window| window == IDENTIFICATION)
        || bytes
            .windows(PROCEDURE.len())
            .any(|window| window == PROCEDURE)
}

fn is_shift_jis_trail(byte: u8) -> bool {
    (0x40..=0x7E).contains(&byte) || (0x80..=0xFC).contains(&byte)
}

fn replacement_count(text: &str) -> usize {
    text.chars().filter(|ch| *ch == '\u{fffd}').count()
}

fn decode_source_bytes<'a>(bytes: &'a [u8], encoding: SourceEncoding) -> Cow<'a, str> {
    match encoding {
        SourceEncoding::Utf8 | SourceEncoding::Auto => String::from_utf8_lossy(bytes),
        SourceEncoding::EucJp => EUC_JP.decode(bytes).0,
        SourceEncoding::ShiftJis => SHIFT_JIS.decode(bytes).0,
        SourceEncoding::Cp037
        | SourceEncoding::Cp1047
        | SourceEncoding::Cp500
        | SourceEncoding::Cp930
        | SourceEncoding::Cp939 => Cow::Owned(decode_ebcdic_bytes(bytes, encoding).0),
    }
}

fn decode_ebcdic_bytes(bytes: &[u8], encoding: SourceEncoding) -> (String, bool) {
    let Some(table) = encoding.ebcdic_table() else {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    };
    let mut out = String::with_capacity(bytes.len());
    let mut saw_dbcs = false;
    let mut i = 0usize;
    while i < bytes.len() {
        let byte = bytes[i];
        if encoding.is_host_dbcs() && byte == 0x0E {
            saw_dbcs = true;
            i += 1;
            while i < bytes.len() && bytes[i] != 0x0F {
                if i + 1 < bytes.len() && bytes[i + 1] != 0x0F {
                    out.push('\u{FFFD}');
                    i += 2;
                } else {
                    out.push('\u{FFFD}');
                    i += 1;
                }
            }
            if i < bytes.len() && bytes[i] == 0x0F {
                i += 1;
            }
            continue;
        }
        if encoding.is_host_dbcs() && byte == 0x0F {
            i += 1;
            continue;
        }
        let scalar = u32::from(table[usize::from(byte)]);
        out.push(char::from_u32(scalar).unwrap_or('\u{FFFD}'));
        i += 1;
    }
    (out, saw_dbcs)
}

fn decode_indicator_byte(byte: u8, encoding: SourceEncoding) -> char {
    if let Some(table) = encoding.ebcdic_table() {
        char::from_u32(u32::from(table[usize::from(byte)])).unwrap_or('\u{FFFD}')
    } else {
        char::from(byte)
    }
}

fn logical_records<'a>(bytes: &'a [u8], encoding: SourceEncoding) -> (Vec<&'a [u8]>, bool) {
    if !encoding.is_ebcdic() {
        return (
            bytes.split(|byte| *byte == b'\n').collect(),
            bytes.ends_with(b"\n"),
        );
    }

    let delimiter = if bytes.contains(&0x0A) {
        Some(0x0A)
    } else if bytes.contains(&0x15) {
        Some(0x15)
    } else if bytes.contains(&0x25) {
        Some(0x25)
    } else {
        None
    };
    if let Some(delimiter) = delimiter {
        let mut records = Vec::new();
        for raw in bytes.split(|byte| *byte == delimiter) {
            if matches!(delimiter, 0x0A | 0x25) && raw.ends_with(&[0x0D]) {
                records.push(&raw[..raw.len() - 1]);
            } else {
                records.push(raw);
            }
        }
        return (records, bytes.ends_with(&[delimiter]));
    }
    if !bytes.is_empty() && bytes.len() % 80 == 0 {
        return (bytes.chunks(80).collect(), false);
    }
    (vec![bytes], false)
}

#[allow(dead_code)]
fn detect_format(bytes: &[u8]) -> SourceFormat {
    detect_format_with_encoding(bytes, detect_encoding(bytes))
}

fn detect_format_with_encoding(bytes: &[u8], encoding: SourceEncoding) -> SourceFormat {
    let mut fixed_votes = 0usize;
    let mut free_votes = 0usize;
    let (records, _) = logical_records(bytes, encoding);
    for raw in records.into_iter().take(250) {
        let line = if !encoding.is_ebcdic() && raw.ends_with(b"\r") {
            &raw[..raw.len().saturating_sub(1)]
        } else {
            raw
        };
        if encoding.is_ebcdic() {
            if decode_source_bytes(line, encoding).trim().is_empty() {
                continue;
            }
        } else if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        if line.len() >= 7 {
            let sequenceish = if encoding.is_ebcdic() {
                line[..6]
                    .iter()
                    .all(|byte| (0xF0..=0xF9).contains(byte) || *byte == 0x40)
            } else {
                line[..6].iter().all(|b| b.is_ascii_digit() || *b == b' ')
            };
            let indicator = decode_indicator_byte(line[6], encoding);
            if sequenceish && matches!(indicator, '*' | '/' | '-') {
                fixed_votes += 3;
            } else if sequenceish && indicator == ' ' {
                fixed_votes += 1;
            }
        }
        let leading = if encoding.is_ebcdic() {
            line.iter().take_while(|byte| **byte == 0x40).count()
        } else {
            line.iter().take_while(|b| **b == b' ').count()
        };
        if !encoding.is_ebcdic() && line[leading..].starts_with(b"*>") {
            free_votes += 2;
        }
        if leading < 6 {
            let upper = decode_source_bytes(line, encoding).to_uppercase();
            let trimmed = upper.trim_start();
            if trimmed.starts_with("*>")
                && (encoding.is_ebcdic() || !line[leading..].starts_with(b"*>"))
            {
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
            if raw.len() <= 7
                || matches!(
                    decode_indicator_byte(raw[6], encoding),
                    '*' | '/' | 'D' | 'd'
                )
            {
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
) -> (Vec<SourceLine>, usize, Vec<EvidenceLine>, Vec<Diagnostic>) {
    let file_arc: Arc<str> = Arc::from(file);
    let mut lines: Vec<SourceLine> = Vec::new();
    let mut evidence_lines: Vec<EvidenceLine> = Vec::new();
    let mut diagnostics = Vec::new();
    let mut physical = 0usize;
    let mut dbcs_reported = false;
    let (records, trailing_delimiter) = logical_records(bytes, encoding);
    for raw in records {
        physical += 1;
        let mut raw = raw;
        if !encoding.is_ebcdic() && raw.ends_with(b"\r") {
            raw = &raw[..raw.len() - 1];
        }
        if !dbcs_reported && encoding.is_host_dbcs() && raw.contains(&0x0E) {
            dbcs_reported = true;
            diagnostics.push(Diagnostic::warn(
                "ebcdic-dbcs-unmapped",
                file,
                physical,
                None,
                "EBCDIC DBCS host data inside SO/SI spans was replaced with U+FFFD".to_string(),
            ));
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
                    (&[][..], ' ', 8)
                } else {
                    let end = raw.len().min(72);
                    (&raw[7..end], decode_indicator_byte(raw[6], encoding), 8)
                }
            }
            SourceFormat::Free => (raw, ' ', 1),
        };

        if matches!(indicator, '*' | '/' | 'D' | 'd') {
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

        if indicator == '-' && !lines.is_empty() {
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
    if trailing_delimiter {
        physical = physical.saturating_sub(1);
    }
    (lines, physical, evidence_lines, diagnostics)
}

fn tokenize_line_cached(
    line: &SourceLine,
    file_id: u32,
    interner: &mut TokenInterner,
) -> Arc<[Token]> {
    let mut tokens = Vec::new();
    scan_line_tokens(
        &line.text,
        line.base_col,
        interner,
        |text, kind, col, first_in_line| {
            tokens.push(Token {
                text,
                kind,
                file: file_id,
                line: line.line as u32,
                col: col as u32,
                first_in_line,
            });
        },
    );
    Arc::from(tokens)
}

fn tokenize_line_into(
    line: &SourceLine,
    file_id: u32,
    tokens: &mut Vec<Token>,
    interner: &mut TokenInterner,
) {
    scan_line_tokens(
        &line.text,
        line.base_col,
        interner,
        |text, kind, col, first_in_line| {
            tokens.push(Token {
                text,
                kind,
                file: file_id,
                line: line.line as u32,
                col: col as u32,
                first_in_line,
            });
        },
    );
}

pub fn tokenize(lines: &[SourceLine]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut interner = TokenInterner::default();
    for line in lines {
        let file_id = intern_file_id(&line.file);
        tokenize_line_into(line, file_id, &mut tokens, &mut interner);
    }
    tokens
}

fn coalesce_numeric_literals(tokens: &[Token]) -> Vec<Token> {
    fn adjacent(left: &Token, right: &Token, width: u32) -> bool {
        left.line == right.line && left.col + width == right.col
    }

    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        let sign_len = if matches!(tokens[i].text.as_str(), "+" | "-")
            && tokens[i].kind == TokenKind::Punct
            && tokens.get(i + 1).is_some_and(|token| {
                token.kind == TokenKind::Number && adjacent(&tokens[i], token, 1)
            }) {
            1
        } else {
            0
        };
        let number_index = i + sign_len;
        if tokens
            .get(number_index)
            .is_some_and(|token| token.kind == TokenKind::Number)
            && tokens.get(number_index + 1).is_some_and(|token| {
                token.kind == TokenKind::Punct
                    && token.text == "."
                    && adjacent(
                        &tokens[number_index],
                        token,
                        tokens[number_index].text.len() as u32,
                    )
            })
            && tokens.get(number_index + 2).is_some_and(|token| {
                token.kind == TokenKind::Number && adjacent(&tokens[number_index + 1], token, 1)
            })
        {
            let first = tokens[i];
            let integer = tokens[number_index];
            let fraction = tokens[number_index + 2];
            let mut text =
                String::with_capacity(sign_len + integer.text.len() + 1 + fraction.text.len());
            if sign_len == 1 {
                text.push_str(&tokens[i].text);
            }
            text.push_str(&integer.text);
            text.push('.');
            text.push_str(&fraction.text);
            let mut token = if sign_len == 1 { first } else { integer };
            token.text = intern_token_str_cached(&text);
            token.kind = TokenKind::Number;
            out.push(token);
            i = number_index + 3;
            continue;
        }
        out.push(tokens[i]);
        i += 1;
    }
    out
}

fn scan_line_tokens(
    text: &str,
    base_col: usize,
    interner: &mut TokenInterner,
    mut emit: impl FnMut(TokenStr, TokenKind, usize, bool),
) {
    if text.is_ascii() {
        scan_ascii_line_tokens(text, base_col, interner, &mut emit);
    } else {
        scan_unicode_line_tokens(text, base_col, interner, &mut emit);
    }
}

fn scan_ascii_line_tokens(
    text: &str,
    base_col: usize,
    interner: &mut TokenInterner,
    emit: &mut impl FnMut(TokenStr, TokenKind, usize, bool),
) {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    let mut first = true;
    while pos < bytes.len() {
        let byte = bytes[pos];
        if byte.is_ascii_whitespace() {
            pos += 1;
            continue;
        }
        let col = base_col + pos;
        if byte == b'"' || byte == b'\'' {
            let quote = byte;
            pos += 1;
            let start = pos;
            let mut scan = pos;
            let mut end = bytes.len();
            let mut doubled = false;
            while scan < bytes.len() {
                if bytes[scan] == quote {
                    if scan + 1 < bytes.len() && bytes[scan + 1] == quote {
                        doubled = true;
                        scan += 2;
                        continue;
                    }
                    end = scan;
                    scan += 1;
                    break;
                }
                scan += 1;
            }
            pos = scan;
            let text = if doubled {
                let mut value = String::with_capacity(end.saturating_sub(start));
                let mut i = start;
                while i < end {
                    if bytes[i] == quote && i + 1 < end && bytes[i + 1] == quote {
                        value.push(quote as char);
                        i += 2;
                    } else {
                        value.push(bytes[i] as char);
                        i += 1;
                    }
                }
                interner.intern(&value)
            } else {
                interner.intern(&text[start..end])
            };
            emit(text, TokenKind::StringLit, col, first);
            first = false;
            continue;
        }

        if byte.is_ascii_alphanumeric() || byte == b'_' {
            let start = pos;
            let mut has_alpha = false;
            let mut has_lowercase = false;
            while pos < bytes.len() {
                let c = bytes[pos];
                if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' {
                    has_alpha |= c.is_ascii_alphabetic() || c == b'_' || c == b'-';
                    has_lowercase |= c.is_ascii_lowercase();
                    pos += 1;
                } else {
                    break;
                }
            }
            let raw = &text[start..pos];
            let word = ascii_word(raw, has_lowercase, interner);
            let kind = if has_alpha {
                TokenKind::Word
            } else {
                TokenKind::Number
            };
            emit(word, kind, col, first);
            first = false;
            continue;
        }

        emit(ascii_punct(byte, interner), TokenKind::Punct, col, first);
        first = false;
        pos += 1;
    }
}

fn scan_unicode_line_tokens(
    text: &str,
    base_col: usize,
    interner: &mut TokenInterner,
    emit: &mut impl FnMut(TokenStr, TokenKind, usize, bool),
) {
    let mut pos = 0usize;
    let mut first = true;
    while pos < text.len() {
        let ch = text[pos..].chars().next().unwrap();
        if ch.is_whitespace() {
            pos += ch.len_utf8();
            continue;
        }
        let col = base_col + pos;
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
            emit(interner.intern(&value), TokenKind::StringLit, col, first);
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
            let upper = text[start..pos].to_uppercase();
            let word = static_token(&upper)
                .map(TokenStr::from)
                .unwrap_or_else(|| interner.intern(&upper));
            let kind = if has_alpha {
                TokenKind::Word
            } else {
                TokenKind::Number
            };
            emit(word, kind, col, first);
            first = false;
            continue;
        }

        emit(punct_char(ch, interner), TokenKind::Punct, col, first);
        first = false;
        pos += ch.len_utf8();
    }
}

fn ascii_word(raw: &str, has_lowercase: bool, interner: &mut TokenInterner) -> TokenStr {
    if !has_lowercase {
        if let Some(word) = static_token(raw) {
            return TokenStr::from(word);
        }
        return interner.intern(raw);
    }
    let upper = raw.to_ascii_uppercase();
    if let Some(word) = static_token(&upper) {
        return TokenStr::from(word);
    }
    interner.intern(&upper)
}

fn ascii_punct(byte: u8, interner: &mut TokenInterner) -> TokenStr {
    let value = match byte {
        b'!' => "!",
        b'#' => "#",
        b'$' => "$",
        b'%' => "%",
        b'&' => "&",
        b'(' => "(",
        b')' => ")",
        b'*' => "*",
        b'+' => "+",
        b',' => ",",
        b'-' => "-",
        b'.' => ".",
        b'/' => "/",
        b':' => ":",
        b';' => ";",
        b'<' => "<",
        b'=' => "=",
        b'>' => ">",
        b'?' => "?",
        b'@' => "@",
        b'[' => "[",
        b'\\' => "\\",
        b']' => "]",
        b'^' => "^",
        b'`' => "`",
        b'{' => "{",
        b'|' => "|",
        b'}' => "}",
        b'~' => "~",
        _ => return interner.intern((byte as char).encode_utf8(&mut [0; 4])),
    };
    TokenStr::from(value)
}

fn punct_char(ch: char, interner: &mut TokenInterner) -> TokenStr {
    if ch.is_ascii() {
        ascii_punct(ch as u8, interner)
    } else {
        interner.intern(&ch.to_string())
    }
}

fn static_token(word: &str) -> Option<&'static str> {
    Some(match word {
        "." => ".",
        "," => ",",
        "(" => "(",
        ")" => ")",
        ":" => ":",
        ";" => ";",
        "MOVE" => "MOVE",
        "TO" => "TO",
        "PERFORM" => "PERFORM",
        "SECTION" => "SECTION",
        "EXIT" => "EXIT",
        "IF" => "IF",
        "END-IF" => "END-IF",
        "EVALUATE" => "EVALUATE",
        "WHEN" => "WHEN",
        "END-EVALUATE" => "END-EVALUATE",
        "CALL" => "CALL",
        "USING" => "USING",
        "PIC" => "PIC",
        "PICTURE" => "PICTURE",
        "VALUE" => "VALUE",
        "REDEFINES" => "REDEFINES",
        "SPACE" => "SPACE",
        "SPACES" => "SPACES",
        "ZERO" => "ZERO",
        "ZEROES" => "ZEROES",
        "ZEROS" => "ZEROS",
        "GO" => "GO",
        "THRU" => "THRU",
        "THROUGH" => "THROUGH",
        "IN" => "IN",
        "OF" => "OF",
        "INITIALIZE" => "INITIALIZE",
        "READ" => "READ",
        "WRITE" => "WRITE",
        "REWRITE" => "REWRITE",
        "DIVISION" => "DIVISION",
        "IDENTIFICATION" => "IDENTIFICATION",
        "DATA" => "DATA",
        "PROCEDURE" => "PROCEDURE",
        "PROGRAM-ID" => "PROGRAM-ID",
        "FILLER" => "FILLER",
        "ACCEPT" => "ACCEPT",
        "ADD" => "ADD",
        "ALTER" => "ALTER",
        "CANCEL" => "CANCEL",
        "CLOSE" => "CLOSE",
        "COMPUTE" => "COMPUTE",
        "CONTINUE" => "CONTINUE",
        "DELETE" => "DELETE",
        "DISPLAY" => "DISPLAY",
        "DIVIDE" => "DIVIDE",
        "ELSE" => "ELSE",
        "END-ACCEPT" => "END-ACCEPT",
        "END-ADD" => "END-ADD",
        "END-CALL" => "END-CALL",
        "END-COMPUTE" => "END-COMPUTE",
        "END-DELETE" => "END-DELETE",
        "END-DIVIDE" => "END-DIVIDE",
        "END-MOVE" => "END-MOVE",
        "END-MULTIPLY" => "END-MULTIPLY",
        "END-PERFORM" => "END-PERFORM",
        "END-READ" => "END-READ",
        "END-RETURN" => "END-RETURN",
        "END-REWRITE" => "END-REWRITE",
        "END-SEARCH" => "END-SEARCH",
        "END-START" => "END-START",
        "END-STRING" => "END-STRING",
        "END-SUBTRACT" => "END-SUBTRACT",
        "END-UNSTRING" => "END-UNSTRING",
        "END-WRITE" => "END-WRITE",
        "GOBACK" => "GOBACK",
        "INITIATE" => "INITIATE",
        "INSPECT" => "INSPECT",
        "MERGE" => "MERGE",
        "MULTIPLY" => "MULTIPLY",
        "OPEN" => "OPEN",
        "RELEASE" => "RELEASE",
        "RETURN" => "RETURN",
        "SEARCH" => "SEARCH",
        "SET" => "SET",
        "SORT" => "SORT",
        "START" => "START",
        "STOP" => "STOP",
        "STRING" => "STRING",
        "SUBTRACT" => "SUBTRACT",
        "UNSTRING" => "UNSTRING",
        "WORKING-STORAGE" => "WORKING-STORAGE",
        "LINKAGE" => "LINKAGE",
        "COPY" => "COPY",
        "REPLACING" => "REPLACING",
        "BY" => "BY",
        "EXEC" => "EXEC",
        "END-EXEC" => "END-EXEC",
        "SQL" => "SQL",
        "CICS" => "CICS",
        "HIGH-VALUE" => "HIGH-VALUE",
        "HIGH-VALUES" => "HIGH-VALUES",
        "LOW-VALUE" => "LOW-VALUE",
        "LOW-VALUES" => "LOW-VALUES",
        "QUOTE" => "QUOTE",
        "QUOTES" => "QUOTES",
        "DEPENDING" => "DEPENDING",
        "ON" => "ON",
        "VARYING" => "VARYING",
        "UNTIL" => "UNTIL",
        "TIMES" => "TIMES",
        "WITH" => "WITH",
        "END" => "END",
        "DECLARATIVES" => "DECLARATIVES",
        "RUN" => "RUN",
        "PROGRAM" => "PROGRAM",
        "01" => "01",
        "02" => "02",
        "03" => "03",
        "04" => "04",
        "05" => "05",
        "06" => "06",
        "07" => "07",
        "08" => "08",
        "09" => "09",
        "10" => "10",
        "11" => "11",
        "12" => "12",
        "13" => "13",
        "14" => "14",
        "15" => "15",
        "16" => "16",
        "17" => "17",
        "18" => "18",
        "19" => "19",
        "20" => "20",
        "21" => "21",
        "22" => "22",
        "23" => "23",
        "24" => "24",
        "25" => "25",
        "26" => "26",
        "27" => "27",
        "28" => "28",
        "29" => "29",
        "30" => "30",
        "31" => "31",
        "32" => "32",
        "33" => "33",
        "34" => "34",
        "35" => "35",
        "36" => "36",
        "37" => "37",
        "38" => "38",
        "39" => "39",
        "40" => "40",
        "41" => "41",
        "42" => "42",
        "43" => "43",
        "44" => "44",
        "45" => "45",
        "46" => "46",
        "47" => "47",
        "48" => "48",
        "49" => "49",
        "66" => "66",
        "77" => "77",
        "78" => "78",
        "88" => "88",
        _ => return None,
    })
}

fn compact(input: &str, max: usize) -> String {
    if input.len() <= max {
        input.to_string()
    } else {
        format!("{}...", &input[..max])
    }
}
