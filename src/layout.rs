use crate::model::{ExpandedSource, Token, TokenKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PicCategory {
    Alphanumeric,
    Numeric,
    NumericEdited,
    Alphabetic,
}

impl PicCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            PicCategory::Alphanumeric => "alphanumeric",
            PicCategory::Numeric => "numeric",
            PicCategory::NumericEdited => "numeric-edited",
            PicCategory::Alphabetic => "alphabetic",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PicSpec {
    pub raw: String,
    pub category: PicCategory,
    pub integer_digits: u32,
    pub fractional_digits: u32,
    pub total_digits: u32,
    pub scale: i32,
    pub signed: bool,
    pub sign_leading: bool,
    pub sign_separate: bool,
    pub display_len: usize,
    pub edited_pattern: Option<String>,
}

impl Default for PicSpec {
    fn default() -> Self {
        Self {
            raw: String::new(),
            category: PicCategory::Alphanumeric,
            integer_digits: 0,
            fractional_digits: 0,
            total_digits: 0,
            scale: 0,
            signed: false,
            sign_leading: false,
            sign_separate: false,
            display_len: 0,
            edited_pattern: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usage {
    Display,
    Comp3,
    Binary,
    Comp5,
    Pointer,
    Index,
}

impl Usage {
    pub fn as_str(self) -> &'static str {
        match self {
            Usage::Display => "DISPLAY",
            Usage::Comp3 => "COMP-3",
            Usage::Binary => "BINARY",
            Usage::Comp5 => "COMP-5",
            Usage::Pointer => "POINTER",
            Usage::Index => "INDEX",
        }
    }

    pub fn is_binary(self) -> bool {
        matches!(
            self,
            Usage::Binary | Usage::Comp5 | Usage::Pointer | Usage::Index
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    File,
    WorkingStorage,
    LocalStorage,
    Linkage,
    Unknown,
}

impl SectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SectionKind::File => "FILE",
            SectionKind::WorkingStorage => "WORKING-STORAGE",
            SectionKind::LocalStorage => "LOCAL-STORAGE",
            SectionKind::Linkage => "LINKAGE",
            SectionKind::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiteralValue {
    Spaces,
    Zeros,
    HighValues,
    LowValues,
    Quotes,
    String(String),
    Number(String),
    Hex(Vec<u8>),
    All(Box<LiteralValue>),
}

impl LiteralValue {
    pub fn json_escape(value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 8);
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
        out
    }

    pub fn java_string(&self) -> String {
        match self {
            LiteralValue::Spaces => " ".to_string(),
            LiteralValue::Zeros => "0".to_string(),
            LiteralValue::HighValues => "\u{ffff}".to_string(),
            LiteralValue::LowValues => "\0".to_string(),
            LiteralValue::Quotes => "\"".to_string(),
            LiteralValue::String(value) | LiteralValue::Number(value) => value.clone(),
            LiteralValue::Hex(bytes) => bytes.iter().map(|byte| *byte as char).collect(),
            LiteralValue::All(value) => value.java_string(),
        }
    }

    pub fn manifest_json(&self) -> String {
        let (kind, value) = match self {
            LiteralValue::Spaces => ("spaces", String::new()),
            LiteralValue::Zeros => ("zeros", String::new()),
            LiteralValue::HighValues => ("high-values", String::new()),
            LiteralValue::LowValues => ("low-values", String::new()),
            LiteralValue::Quotes => ("quotes", String::new()),
            LiteralValue::String(value) => ("string", value.clone()),
            LiteralValue::Number(value) => ("number", value.clone()),
            LiteralValue::Hex(bytes) => ("hex", hex_encode(bytes)),
            LiteralValue::All(value) => ("all", value.java_string()),
        };
        format!(
            "{{\"kind\":\"{}\",\"value\":\"{}\"}}",
            kind,
            LiteralValue::json_escape(&value)
        )
    }
}

#[derive(Debug, Clone)]
pub struct ConditionValue {
    pub low: LiteralValue,
    pub high: Option<LiteralValue>,
}

#[derive(Debug, Clone)]
pub struct Condition88 {
    pub name: String,
    pub item_index: usize,
    pub values: Vec<ConditionValue>,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct LayoutItem {
    pub id: usize,
    pub name: String,
    pub level: u8,
    pub section: SectionKind,
    pub file_record: Option<String>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub pic: Option<PicSpec>,
    pub usage: Option<Usage>,
    pub effective_usage: Usage,
    pub occurs: u32,
    pub min_occurs: Option<usize>,
    pub stride: usize,
    pub depending_on: Option<String>,
    pub indexed_by: Vec<String>,
    pub redefines: Option<String>,
    pub byte_offset: usize,
    pub element_byte_len: usize,
    pub byte_length: usize,
    pub value: Option<LiteralValue>,
    pub conditions: Vec<usize>,
    pub is_filler: bool,
    pub file: String,
    pub line: usize,
}

impl LayoutItem {
    pub fn is_elementary(&self) -> bool {
        self.children.is_empty() && self.pic.is_some()
    }

    pub fn category(&self) -> Option<PicCategory> {
        self.pic.as_ref().map(|pic| pic.category)
    }

    pub fn qualified_name(&self, layout: &Layout) -> String {
        let mut parts = vec![self.name.as_str()];
        let mut parent = self.parent;
        while let Some(index) = parent {
            let item = &layout.items[index];
            if item.level != 66 && item.level != 88 {
                parts.push(item.name.as_str());
            }
            parent = item.parent;
        }
        parts.into_iter().collect::<Vec<_>>().join(" OF ")
    }
}

#[derive(Debug, Clone)]
pub struct FileLayout {
    pub select_name: String,
    pub assign: Option<String>,
    pub assign_kind: Option<String>,
    pub organization: String,
    pub status: Option<String>,
    pub record_root: Option<usize>,
    pub record_len: usize,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub items: Vec<LayoutItem>,
    pub roots: Vec<usize>,
    pub working_roots: Vec<usize>,
    pub local_roots: Vec<usize>,
    pub linkage_roots: Vec<usize>,
    pub file_roots: Vec<usize>,
    pub files: Vec<FileLayout>,
    pub conditions: Vec<Condition88>,
    pub unresolved_copies: Vec<String>,
    pub diagnostics: Vec<String>,
    by_name: HashMap<String, Vec<usize>>,
    condition_by_name: HashMap<String, usize>,
}

impl Layout {
    pub fn resolve(&self, name: &str) -> Option<usize> {
        let indexes = self.by_name.get(&canonical_name(name))?;
        if indexes.len() == 1 {
            indexes.first().copied()
        } else {
            None
        }
    }

    pub fn resolve_lenient(&self, name: &str) -> Option<usize> {
        self.by_name
            .get(&canonical_name(name))
            .and_then(|indexes| indexes.first().copied())
    }

    pub fn resolve_qualified(&self, name: &str, qualifiers: &[String]) -> Option<usize> {
        let canonical = canonical_name(name);
        let indexes = self.by_name.get(&canonical)?;
        if qualifiers.is_empty() {
            return indexes.first().copied();
        }
        let wanted: Vec<String> = qualifiers.iter().map(|part| canonical_name(part)).collect();
        indexes.iter().copied().find(|index| {
            let mut parent = self.items[*index].parent;
            let mut pos = 0usize;
            while let Some(item_index) = parent {
                if pos < wanted.len() && self.items[item_index].name == wanted[pos] {
                    pos += 1;
                    if pos == wanted.len() {
                        return true;
                    }
                }
                parent = self.items[item_index].parent;
            }
            false
        })
    }

    pub fn resolve_condition(&self, name: &str) -> Option<usize> {
        self.condition_by_name.get(&canonical_name(name)).copied()
    }

    pub fn storage_key(&self, index: usize) -> String {
        let root = self.root_of(index);
        let storage_root = self.storage_root(root);
        let item = &self.items[storage_root];
        let root_name = canonical_name(&item.name);
        let prefix = match item.section {
            SectionKind::WorkingStorage => "WS",
            SectionKind::LocalStorage => "LS",
            SectionKind::Linkage => "LK",
            SectionKind::File => "FILE",
            SectionKind::Unknown => "WS",
        };
        if item.section == SectionKind::File {
            if let Some(file) = &item.file_record {
                return format!("FILE.{file}.{root_name}#{storage_root}");
            }
        }
        format!("{prefix}.{root_name}#{storage_root}")
    }

    pub fn root_of(&self, mut index: usize) -> usize {
        while let Some(parent) = self.items[index].parent {
            index = parent;
        }
        index
    }

    fn redefines_target_root(&self, root: usize) -> Option<usize> {
        let target = self.items[root].redefines.as_ref()?;
        let candidates = self.by_name.get(&canonical_name(target))?;
        candidates
            .iter()
            .copied()
            .map(|index| self.root_of(index))
            .filter(|candidate| {
                *candidate != root
                    && self.items[*candidate].parent.is_none()
                    && self.items[*candidate].section == self.items[root].section
                    && self.items[*candidate].level == self.items[root].level
            })
            .filter(|candidate| *candidate < root)
            .last()
    }

    pub fn storage_root(&self, root: usize) -> usize {
        let mut current = root;
        let mut seen = BTreeSet::new();
        while seen.insert(current) {
            let Some(target) = self.redefines_target_root(current) else {
                break;
            };
            current = target;
        }
        current
    }

    pub fn root_len(&self, root: usize) -> usize {
        let storage_root = self.storage_root(root);
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.parent.is_none())
            .filter(|(index, item)| {
                item.section == self.items[storage_root].section
                    && self.storage_root(*index) == storage_root
            })
            .map(|(_, item)| item.byte_length)
            .max()
            .unwrap_or_else(|| self.items[storage_root].byte_length)
            .max(1)
    }

    pub fn lookup_index_name(&self, name: &str) -> bool {
        let canonical = canonical_name(name);
        self.items.iter().any(|item| {
            item.indexed_by
                .iter()
                .any(|index_name| canonical_name(index_name) == canonical)
        })
    }
}

pub fn canonical_name(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_uppercase()
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || text.len() % 2 != 0 || !text.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        out.push(((high << 4) | low) as u8);
    }
    Some(out)
}

pub fn parse_layout(expanded: &ExpandedSource) -> Layout {
    let tokens = &expanded.tokens;
    let files = &expanded.token_files;
    let data_pos = find_division(tokens, "DATA");
    let proc_pos = find_division(tokens, "PROCEDURE").unwrap_or(tokens.len());
    let env_pos = find_division(tokens, "ENVIRONMENT");
    let selects = env_pos
        .map(|pos| parse_select_clauses(tokens, pos, data_pos.unwrap_or(tokens.len())))
        .unwrap_or_default();

    let mut parser = LayoutParser {
        tokens,
        files,
        end: proc_pos,
        items: Vec::new(),
        conditions: Vec::new(),
        diagnostics: Vec::new(),
        section: SectionKind::Unknown,
        current_file: None,
        level_stack: Vec::new(),
        last_item: None,
        fd_order: Vec::new(),
    };

    if let Some(start) = data_pos {
        parser.scan(start + 2);
    }

    let mut layout = Layout {
        items: parser.items,
        roots: Vec::new(),
        working_roots: Vec::new(),
        local_roots: Vec::new(),
        linkage_roots: Vec::new(),
        file_roots: Vec::new(),
        files: Vec::new(),
        conditions: parser.conditions,
        unresolved_copies: expanded
            .copies
            .iter()
            .filter(|copy| copy.status != "resolved" && copy.status != "resolved-template")
            .map(|copy| copy.name.clone())
            .collect(),
        diagnostics: parser.diagnostics,
        by_name: HashMap::new(),
        condition_by_name: HashMap::new(),
    };

    add_implicit_host_items(&mut layout);
    compute_offsets(&mut layout);
    for (index, item) in layout.items.iter().enumerate() {
        if item.level != 88 && item.level != 66 {
            layout
                .by_name
                .entry(item.name.clone())
                .or_default()
                .push(index);
        }
    }
    for (index, condition) in layout.conditions.iter().enumerate() {
        layout
            .condition_by_name
            .entry(canonical_name(&condition.name))
            .or_insert(index);
    }

    for index in 0..layout.items.len() {
        let item = &layout.items[index];
        if item.parent.is_none() && item.level != 88 && item.level != 66 {
            layout.roots.push(index);
            match item.section {
                SectionKind::WorkingStorage => layout.working_roots.push(index),
                SectionKind::LocalStorage => layout.local_roots.push(index),
                SectionKind::Linkage => layout.linkage_roots.push(index),
                SectionKind::File => layout.file_roots.push(index),
                SectionKind::Unknown => {}
            }
        }
    }

    let mut by_select: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for index in &layout.file_roots {
        if let Some(file) = &layout.items[*index].file_record {
            by_select.entry(file.clone()).or_default().push(*index);
        }
    }
    for fd in parser.fd_order {
        let record_root = by_select.get(&fd).and_then(|roots| roots.first()).copied();
        let record_len = record_root
            .map(|root| layout.items[root].byte_length)
            .unwrap_or(0);
        layout.files.push(FileLayout {
            assign: selects.get(&fd).and_then(|select| select.assign.clone()),
            assign_kind: selects
                .get(&fd)
                .and_then(|select| select.assign_kind.clone()),
            organization: selects
                .get(&fd)
                .and_then(|select| select.organization.clone())
                .unwrap_or_else(|| "SEQUENTIAL".to_string()),
            status: selects.get(&fd).and_then(|select| select.status.clone()),
            select_name: fd,
            record_root,
            record_len,
        });
    }
    for (select, roots) in by_select {
        if layout.files.iter().any(|file| file.select_name == select) {
            continue;
        }
        let record_root = roots.first().copied();
        layout.files.push(FileLayout {
            select_name: select.clone(),
            assign: selects
                .get(&select)
                .and_then(|select| select.assign.clone()),
            assign_kind: selects
                .get(&select)
                .and_then(|select| select.assign_kind.clone()),
            organization: selects
                .get(&select)
                .and_then(|select| select.organization.clone())
                .unwrap_or_else(|| "SEQUENTIAL".to_string()),
            status: selects
                .get(&select)
                .and_then(|select| select.status.clone()),
            record_root,
            record_len: record_root
                .map(|root| layout.items[root].byte_length)
                .unwrap_or(0),
        });
    }

    layout
}

fn add_implicit_host_items(layout: &mut Layout) {
    fn defined(layout: &Layout, name: &str) -> bool {
        layout
            .items
            .iter()
            .any(|item| item.level != 88 && item.name == canonical_name(name))
    }

    fn add(layout: &mut Layout, name: &str, pic: &str, usage: Usage, value: Option<LiteralValue>) {
        if defined(layout, name) {
            return;
        }
        let id = layout.items.len();
        let parsed_pic = parse_pic(pic);
        layout.items.push(LayoutItem {
            id,
            name: canonical_name(name),
            level: 1,
            section: SectionKind::WorkingStorage,
            file_record: None,
            parent: None,
            children: Vec::new(),
            pic: Some(parsed_pic),
            usage: Some(usage),
            effective_usage: usage,
            occurs: 1,
            min_occurs: None,
            stride: 0,
            depending_on: None,
            indexed_by: Vec::new(),
            redefines: None,
            byte_offset: 0,
            element_byte_len: 0,
            byte_length: 0,
            value,
            conditions: Vec::new(),
            is_filler: false,
            file: "<implicit-cics-db2>".into(),
            line: 0,
        });
    }

    fn binary(layout: &mut Layout, name: &str, pic: &str) {
        add(
            layout,
            name,
            pic,
            Usage::Binary,
            Some(LiteralValue::Number("0".into())),
        );
    }

    fn comp3(layout: &mut Layout, name: &str, pic: &str) {
        add(
            layout,
            name,
            pic,
            Usage::Comp3,
            Some(LiteralValue::Number("0".into())),
        );
    }

    fn alphanumeric(layout: &mut Layout, name: &str, len: usize) {
        add(
            layout,
            name,
            &format!("X({len})"),
            Usage::Display,
            Some(LiteralValue::Spaces),
        );
    }

    fn constant(layout: &mut Layout, name: &str, byte: u8) {
        add(
            layout,
            name,
            "X",
            Usage::Display,
            Some(LiteralValue::String((byte as char).to_string())),
        );
    }

    // COBOL and IBM host special registers. RETURN-CODE is additionally intercepted in
    // the Java generator and mapped onto ProgramContext.returnCode.
    binary(layout, "RETURN-CODE", "S9(9)");
    binary(layout, "TALLY", "S9(9)");
    binary(layout, "SORT-RETURN", "S9(4)");

    // CICS Execute Interface Block fields normally supplied implicitly through DFHEIBLK.
    comp3(layout, "EIBTIME", "S9(7)");
    comp3(layout, "EIBDATE", "S9(7)");
    alphanumeric(layout, "EIBTRNID", 4);
    comp3(layout, "EIBTASKN", "S9(7)");
    alphanumeric(layout, "EIBTRMID", 4);
    binary(layout, "EIBCPOSN", "S9(4)");
    binary(layout, "EIBCALEN", "S9(4)");
    alphanumeric(layout, "EIBAID", 1);
    alphanumeric(layout, "EIBFN", 2);
    alphanumeric(layout, "EIBRCODE", 6);
    alphanumeric(layout, "EIBDS", 8);
    alphanumeric(layout, "EIBREQID", 8);
    alphanumeric(layout, "EIBRSRCE", 8);
    binary(layout, "EIBRESP", "S9(8)");
    binary(layout, "EIBRESP2", "S9(8)");

    // Minimal DB2 SQL communication area used by translated EXEC SQL statements.
    binary(layout, "SQLCODE", "S9(9)");
    alphanumeric(layout, "SQLSTATE", 5);
    alphanumeric(layout, "SQLERRMC", 70);

    // DFHAID attention identifier constants.
    constant(layout, "DFHENTER", 0x7d);
    constant(layout, "DFHCLEAR", 0x6d);
    constant(layout, "DFHPA1", 0x6c);
    constant(layout, "DFHPA2", 0x6e);
    constant(layout, "DFHPA3", 0x6b);
    for key in 1..=9u8 {
        constant(layout, &format!("DFHPF{key}"), 0xf0 + key);
    }
    for (key, byte) in [(10u8, 0x7au8), (11, 0x7b), (12, 0x7c)] {
        constant(layout, &format!("DFHPF{key}"), byte);
    }
    for key in 13..=21u8 {
        constant(layout, &format!("DFHPF{key}"), 0xc1 + (key - 13));
    }
    for (key, byte) in [(22u8, 0x4au8), (23, 0x4b), (24, 0x4c)] {
        constant(layout, &format!("DFHPF{key}"), byte);
    }

    // Frequently used DFHBMSCA attribute bytes. The values are the portable graphic
    // representations of the corresponding 3270 attribute combinations.
    constant(layout, "DFHBMFSE", 0xc1);
    constant(layout, "DFHBMASK", 0xf0);
    constant(layout, "DFHBMUNP", 0x40);
    constant(layout, "DFHBMUNN", 0x50);
    constant(layout, "DFHBMPRO", 0x60);
    constant(layout, "DFHBMBRY", 0xc8);
    constant(layout, "DFHBMPRF", 0x61);
    constant(layout, "DFHDFFR", 0x40);
    constant(layout, "DFHDFCOL", 0x00);
    constant(layout, "DFHRED", 0xf2);
    constant(layout, "DFHGREEN", 0xf4);
    constant(layout, "DFHYELLO", 0xf6);
    constant(layout, "DFHBLUE", 0xf1);
    constant(layout, "DFHTURQ", 0xf5);
    constant(layout, "DFHPINK", 0xf3);
    constant(layout, "DFHNEUTR", 0xf7);
    constant(layout, "DFHBLINK", 0xf1);
    constant(layout, "DFHUNDLN", 0xf4);
    constant(layout, "DFHREVRS", 0xf2);
    constant(layout, "DFHALL", 0xff);
    constant(layout, "DFHDFT", 0xff);
}

fn find_division(tokens: &[Token], name: &str) -> Option<usize> {
    tokens
        .windows(2)
        .position(|pair| pair[0].text == name && pair[1].text == "DIVISION")
}

#[derive(Default)]
struct SelectClauses {
    assign: Option<String>,
    assign_kind: Option<String>,
    organization: Option<String>,
    status: Option<String>,
}

fn parse_select_clauses(
    tokens: &[Token],
    env_pos: usize,
    end: usize,
) -> HashMap<String, SelectClauses> {
    let mut out = HashMap::new();
    let mut i = env_pos;
    while i + 1 < end && i + 1 < tokens.len() {
        if tokens[i].text == "SELECT" && is_name(&tokens[i + 1]) {
            let name = canonical_name(&tokens[i + 1].text);
            let mut clauses = SelectClauses::default();
            let mut j = i + 2;
            while j < end && j < tokens.len() {
                if tokens[j].text == "SELECT" || tokens[j].text == "DATA" {
                    break;
                }
                if tokens[j].text == "ASSIGN" && j + 1 < tokens.len() {
                    let mut value_index = j + 1;
                    if tokens[value_index].text == "TO" {
                        value_index += 1;
                    }
                    let mut external = false;
                    if tokens
                        .get(value_index)
                        .is_some_and(|token| token.text == "EXTERNAL")
                    {
                        external = true;
                        value_index += 1;
                    }
                    if let Some(value) = tokens.get(value_index) {
                        clauses.assign = Some(value.text.to_string());
                        clauses.assign_kind = Some(
                            if value.kind == TokenKind::StringLit {
                                "literal"
                            } else if external {
                                "external"
                            } else {
                                "ddname"
                            }
                            .to_string(),
                        );
                    }
                }
                if tokens[j].text == "ORGANIZATION" {
                    let mut value_index = j + 1;
                    if tokens
                        .get(value_index)
                        .is_some_and(|token| token.text == "IS")
                    {
                        value_index += 1;
                    }
                    match tokens.get(value_index).map(|token| token.text.as_str()) {
                        Some("LINE")
                            if tokens
                                .get(value_index + 1)
                                .is_some_and(|token| token.text == "SEQUENTIAL") =>
                        {
                            clauses.organization = Some("LINE-SEQUENTIAL".to_string());
                        }
                        Some("SEQUENTIAL") => {
                            clauses.organization = Some("SEQUENTIAL".to_string());
                        }
                        Some("INDEXED") => {
                            clauses.organization = Some("INDEXED".to_string());
                        }
                        Some("RELATIVE") => {
                            clauses.organization = Some("RELATIVE".to_string());
                        }
                        _ => {}
                    }
                }
                if tokens[j].text == "FILE"
                    && tokens
                        .get(j + 1)
                        .is_some_and(|token| token.text == "STATUS")
                {
                    let mut value_index = j + 2;
                    if tokens
                        .get(value_index)
                        .is_some_and(|token| token.text == "IS")
                    {
                        value_index += 1;
                    }
                    if let Some(value) = tokens.get(value_index) {
                        if is_name(value) {
                            clauses.status = Some(canonical_name(&value.text));
                        }
                    }
                }
                if tokens[j].text == "." {
                    break;
                }
                j += 1;
            }
            out.insert(name, clauses);
            i = j;
        }
        i += 1;
    }
    out
}

struct LayoutParser<'a> {
    tokens: &'a [Token],
    files: &'a HashMap<u32, std::sync::Arc<str>>,
    end: usize,
    items: Vec<LayoutItem>,
    conditions: Vec<Condition88>,
    diagnostics: Vec<String>,
    section: SectionKind,
    current_file: Option<String>,
    level_stack: Vec<(u8, usize)>,
    last_item: Option<usize>,
    fd_order: Vec<String>,
}

impl<'a> LayoutParser<'a> {
    fn scan(&mut self, start: usize) {
        let mut i = start;
        while i < self.end && i < self.tokens.len() {
            if self.is_section_header(i) {
                self.section = self.section_at(i);
                self.current_file = None;
                self.level_stack.clear();
                i = self.skip_line(i);
                continue;
            }
            if self.tokens[i].text == "FD" || self.tokens[i].text == "SD" {
                if i + 1 < self.tokens.len() && is_name(&self.tokens[i + 1]) {
                    let file = canonical_name(&self.tokens[i + 1].text);
                    self.current_file = Some(file.clone());
                    if !self.fd_order.contains(&file) {
                        self.fd_order.push(file);
                    }
                }
                i = self.skip_line(i);
                continue;
            }
            if self.is_item_start(i) {
                i = self.parse_item(i);
                continue;
            }
            i += 1;
        }
    }

    fn skip_line(&self, mut i: usize) -> usize {
        i += 1;
        while i < self.tokens.len() && !self.tokens[i].first_in_line {
            i += 1;
        }
        i
    }

    fn section_at(&self, i: usize) -> SectionKind {
        let first = self.tokens[i].text.as_str();
        if first == "FILE" {
            SectionKind::File
        } else if first == "WORKING-STORAGE" {
            SectionKind::WorkingStorage
        } else if first == "LOCAL-STORAGE" {
            SectionKind::LocalStorage
        } else if first == "LINKAGE" {
            SectionKind::Linkage
        } else {
            SectionKind::Unknown
        }
    }

    fn is_section_header(&self, i: usize) -> bool {
        i + 1 < self.tokens.len()
            && matches!(
                self.tokens[i].text.as_str(),
                "FILE" | "WORKING-STORAGE" | "LOCAL-STORAGE" | "LINKAGE"
            )
            && self.tokens[i + 1].text == "SECTION"
    }

    fn is_item_start(&self, i: usize) -> bool {
        if i >= self.tokens.len() || self.tokens[i].kind != TokenKind::Number {
            return false;
        }
        if !self.tokens[i].first_in_line {
            return false;
        }
        let Ok(level) = self.tokens[i].text.parse::<u8>() else {
            return false;
        };
        if !((1..=49).contains(&level) || [66, 77, 78, 88].contains(&level)) {
            return false;
        }
        i + 1 < self.tokens.len() && is_name(&self.tokens[i + 1])
    }

    fn parse_item(&mut self, start: usize) -> usize {
        let level = self.tokens[start].text.parse::<u8>().unwrap_or(1);
        let name_token = &self.tokens[start + 1];
        let original_name = name_token.text.to_string();
        let is_filler = original_name == "FILLER";
        let name = if is_filler {
            format!("FILLER@{}-{}", name_token.line, start)
        } else {
            canonical_name(&original_name)
        };
        let file = self
            .files
            .get(&name_token.file)
            .map(|value| value.to_string())
            .unwrap_or_default();
        let line = name_token.line as usize;

        while self
            .level_stack
            .last()
            .is_some_and(|(parent_level, _)| *parent_level >= level)
        {
            self.level_stack.pop();
        }
        let parent = if level == 88 || level == 66 {
            None
        } else {
            self.level_stack.last().map(|(_, index)| *index)
        };

        let mut end = start + 2;
        while end < self.end && end < self.tokens.len() {
            if self.is_item_start(end)
                || self.is_section_header(end)
                || self.tokens[end].text == "FD"
            {
                break;
            }
            end += 1;
        }
        let clauses = &self.tokens[start + 2..end];
        let parsed = ParsedClauses::parse(clauses);

        if level == 88 {
            let Some(item_index) = self.last_item else {
                return end;
            };
            let condition_index = self.conditions.len();
            self.conditions.push(Condition88 {
                name: name.clone(),
                item_index,
                values: parsed.condition_values,
                file,
                line,
            });
            self.items[item_index].conditions.push(condition_index);
            return end;
        }

        let id = self.items.len();
        self.items.push(LayoutItem {
            id,
            name,
            level,
            section: self.section,
            file_record: if self.section == SectionKind::File {
                self.current_file.clone()
            } else {
                None
            },
            parent,
            children: Vec::new(),
            pic: parsed.pic,
            usage: parsed.usage,
            effective_usage: Usage::Display,
            occurs: parsed.occurs.max(1),
            min_occurs: parsed.min_occurs,
            stride: 0,
            depending_on: parsed.depending_on,
            indexed_by: parsed.indexed_by,
            redefines: parsed.redefines,
            byte_offset: 0,
            element_byte_len: 0,
            byte_length: 0,
            value: parsed.value,
            conditions: Vec::new(),
            is_filler,
            file,
            line,
        });
        if let Some(parent) = parent {
            self.items[parent].children.push(id);
        }
        if level != 66 && level != 78 {
            self.level_stack.push((level, id));
            self.last_item = Some(id);
        }
        end
    }
}

struct ParsedClauses {
    pic: Option<PicSpec>,
    usage: Option<Usage>,
    occurs: u32,
    min_occurs: Option<usize>,
    depending_on: Option<String>,
    indexed_by: Vec<String>,
    redefines: Option<String>,
    value: Option<LiteralValue>,
    condition_values: Vec<ConditionValue>,
}

impl ParsedClauses {
    fn parse(tokens: &[Token]) -> Self {
        let mut out = Self {
            pic: None,
            usage: None,
            occurs: 1,
            min_occurs: None,
            depending_on: None,
            indexed_by: Vec::new(),
            redefines: None,
            value: None,
            condition_values: Vec::new(),
        };
        let mut i = 0usize;
        while i < tokens.len() {
            match tokens[i].text.as_str() {
                "PIC" | "PICTURE" => {
                    let mut j = i + 1;
                    if j < tokens.len() && tokens[j].text == "IS" {
                        j += 1;
                    }
                    let mut raw = String::new();
                    while j < tokens.len()
                        && !is_clause_keyword(&tokens[j])
                        && tokens[j].text != "."
                    {
                        raw.push_str(&tokens[j].text);
                        j += 1;
                    }
                    if !raw.is_empty() {
                        out.pic = Some(parse_pic(&raw));
                    }
                    i = j;
                    continue;
                }
                "REDEFINES" => {
                    if i + 1 < tokens.len() && is_name(&tokens[i + 1]) {
                        out.redefines = Some(canonical_name(&tokens[i + 1].text));
                        i += 2;
                        continue;
                    }
                }
                "OCCURS" => {
                    if i + 1 < tokens.len() {
                        if let Ok(first_count) = tokens[i + 1].text.parse::<u32>() {
                            let mut max_count = first_count;
                            if tokens.get(i + 2).is_some_and(|token| token.text == "TO") {
                                if let Some(Ok(second_count)) =
                                    tokens.get(i + 3).map(|token| token.text.parse::<u32>())
                                {
                                    max_count = second_count;
                                    out.min_occurs = Some(first_count as usize);
                                }
                            }
                            out.occurs = max_count.max(1);
                        }
                    }
                    let mut j = i + 2;
                    while j < tokens.len()
                        && tokens[j].text != "."
                        && !is_clause_keyword_late(&tokens[j])
                    {
                        if tokens[j].text == "DEPENDING" {
                            let mut k = j + 1;
                            if k < tokens.len() && tokens[k].text == "ON" {
                                k += 1;
                            }
                            if k < tokens.len() && is_name(&tokens[k]) {
                                let mut name = canonical_name(&tokens[k].text);
                                k += 1;
                                if k + 1 < tokens.len()
                                    && matches!(tokens[k].text.as_str(), "OF" | "IN")
                                    && is_name(&tokens[k + 1])
                                {
                                    name.push_str(" OF ");
                                    name.push_str(&canonical_name(&tokens[k + 1].text));
                                }
                                out.depending_on = Some(name);
                            }
                        }
                        if tokens[j].text == "INDEXED" {
                            let mut k = j + 1;
                            if k < tokens.len() && tokens[k].text == "BY" {
                                k += 1;
                            }
                            while k < tokens.len() && is_name(&tokens[k]) {
                                out.indexed_by.push(canonical_name(&tokens[k].text));
                                k += 1;
                                if k < tokens.len() && tokens[k].text == "," {
                                    k += 1;
                                } else {
                                    break;
                                }
                            }
                            j = k;
                            continue;
                        }
                        j += 1;
                    }
                    i = j;
                    continue;
                }
                "USAGE" => {
                    let mut j = i + 1;
                    if j < tokens.len() && tokens[j].text == "IS" {
                        j += 1;
                    }
                    if j < tokens.len() {
                        out.usage = parse_usage(&tokens[j].text);
                        i = j + 1;
                        continue;
                    }
                }
                "COMP-3" | "PACKED-DECIMAL" | "COMP" | "COMP-4" | "COMP-5" | "BINARY"
                | "POINTER" | "INDEX" => {
                    out.usage = parse_usage(&tokens[i].text);
                }
                "DISPLAY" => {
                    out.usage = Some(Usage::Display);
                }
                "SIGN" => {
                    let mut j = i + 1;
                    if j < tokens.len() && tokens[j].text == "IS" {
                        j += 1;
                    }
                    let leading = j < tokens.len() && tokens[j].text == "LEADING";
                    let mut separate = false;
                    while j < tokens.len()
                        && tokens[j].text != "."
                        && !is_clause_keyword_late(&tokens[j])
                    {
                        separate |= tokens[j].text == "SEPARATE";
                        j += 1;
                    }
                    if let Some(pic) = &mut out.pic {
                        pic.sign_leading = leading;
                        pic.sign_separate = separate;
                    }
                    i = j;
                    continue;
                }
                "VALUE" | "VALUES" => {
                    let (value, values, next) = parse_value_clause(tokens, i + 1);
                    out.value = value;
                    out.condition_values = values;
                    i = next;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        out
    }
}

fn is_name(token: &Token) -> bool {
    matches!(token.kind, TokenKind::Word | TokenKind::Number)
}

fn is_clause_keyword(token: &Token) -> bool {
    matches!(
        token.text.as_str(),
        "VALUE"
            | "VALUES"
            | "REDEFINES"
            | "OCCURS"
            | "USAGE"
            | "SIGN"
            | "JUSTIFIED"
            | "JUST"
            | "BLANK"
            | "SYNC"
            | "SYNCHRONIZED"
            | "COMP-3"
            | "PACKED-DECIMAL"
            | "COMP"
            | "COMP-4"
            | "COMP-5"
            | "BINARY"
            | "POINTER"
            | "INDEX"
            | "DISPLAY"
    )
}

fn is_clause_keyword_late(token: &Token) -> bool {
    matches!(
        token.text.as_str(),
        "PIC" | "PICTURE" | "VALUE" | "VALUES" | "REDEFINES" | "OCCURS" | "USAGE" | "SIGN"
    )
}

fn parse_usage(value: &str) -> Option<Usage> {
    match value {
        "COMP-3" | "PACKED-DECIMAL" => Some(Usage::Comp3),
        "COMP" | "COMP-4" | "BINARY" => Some(Usage::Binary),
        "COMP-5" => Some(Usage::Comp5),
        "POINTER" => Some(Usage::Pointer),
        "INDEX" => Some(Usage::Index),
        "DISPLAY" => Some(Usage::Display),
        _ => None,
    }
}

fn parse_value_clause(
    tokens: &[Token],
    start: usize,
) -> (Option<LiteralValue>, Vec<ConditionValue>, usize) {
    let mut i = start;
    if i < tokens.len() && tokens[i].text == "IS" {
        i += 1;
    }
    let mut first = None;
    let mut values = Vec::new();
    while i < tokens.len() {
        if tokens[i].text == "." || is_clause_keyword_late(&tokens[i]) {
            break;
        }
        if tokens[i].text == "ARE" || tokens[i].text == "," {
            i += 1;
            continue;
        }
        let Some(low) = literal_at(tokens, i) else {
            break;
        };
        let (low_value, consumed) = low;
        i += consumed;
        let mut high = None;
        if i < tokens.len() && (tokens[i].text == "THRU" || tokens[i].text == "THROUGH") {
            i += 1;
            if i < tokens.len() {
                if let Some((high_value, consumed)) = literal_at(tokens, i) {
                    high = Some(high_value);
                    i += consumed;
                }
            }
        }
        if first.is_none() {
            first = Some(low_value.clone());
        }
        values.push(ConditionValue {
            low: low_value,
            high,
        });
        if i < tokens.len() && tokens[i].text == "," {
            i += 1;
        }
    }
    (first, values, i)
}

fn literal_at(tokens: &[Token], index: usize) -> Option<(LiteralValue, usize)> {
    let token = tokens.get(index)?;
    match token.kind {
        TokenKind::StringLit => Some((LiteralValue::String(token.text.to_string()), 1)),
        TokenKind::Number => {
            let mut value = token.text.to_string();
            let mut consumed = 1;
            if index + 2 < tokens.len()
                && tokens[index + 1].text == "."
                && tokens[index + 1].col == token.col + token.text.len() as u32
                && tokens[index + 2].kind == TokenKind::Number
                && tokens[index + 2].col == tokens[index + 1].col + 1
            {
                value.push('.');
                value.push_str(&tokens[index + 2].text);
                consumed = 3;
            }
            Some((LiteralValue::Number(value), consumed))
        }
        TokenKind::Word => {
            let upper = token.text.as_str();
            if upper == "ALL" {
                if let Some((inner, consumed)) = literal_at(tokens, index + 1) {
                    return Some((LiteralValue::All(Box::new(inner)), consumed + 1));
                }
            }
            if upper == "X" {
                if let Some(hex) = tokens.get(index + 1) {
                    if hex.kind == TokenKind::StringLit
                        && hex.line == token.line
                        && hex.col == token.col + 1
                    {
                        if let Some(bytes) = decode_hex(&hex.text) {
                            return Some((LiteralValue::Hex(bytes), 2));
                        }
                    }
                }
            }
            let value = match upper {
                "SPACE" | "SPACES" => LiteralValue::Spaces,
                "ZERO" | "ZEROS" | "ZEROES" => LiteralValue::Zeros,
                "HIGH-VALUE" | "HIGH-VALUES" => LiteralValue::HighValues,
                "LOW-VALUE" | "LOW-VALUES" => LiteralValue::LowValues,
                "QUOTE" | "QUOTES" => LiteralValue::Quotes,
                _ => return None,
            };
            Some((value, 1))
        }
        TokenKind::Punct => {
            if token.text == "+" || token.text == "-" {
                if let Some((LiteralValue::Number(number), consumed)) =
                    literal_at(tokens, index + 1)
                {
                    return Some((
                        LiteralValue::Number(format!("{}{}", token.text, number)),
                        consumed + 1,
                    ));
                }
            }
            None
        }
    }
}

pub fn parse_pic(raw: &str) -> PicSpec {
    let compact: String = raw
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let expanded = expand_pic(&compact);
    let mut spec = PicSpec {
        raw: compact.clone(),
        ..PicSpec::default()
    };
    if expanded.is_empty() {
        return spec;
    }

    let has_alpha = expanded.chars().any(|ch| matches!(ch, 'X' | 'A'));
    let edited = expanded.chars().any(|ch| {
        matches!(
            ch,
            'Z' | '*' | ',' | '.' | '+' | '-' | '/' | 'B' | '0' | '$'
        )
    }) && expanded.chars().any(|ch| matches!(ch, '9' | 'Z' | '*'));
    let numeric = expanded.chars().any(|ch| matches!(ch, '9' | 'Z' | '*'))
        || expanded.contains('V')
        || expanded.contains('P');
    spec.category = if edited && numeric {
        PicCategory::NumericEdited
    } else if numeric && !has_alpha {
        PicCategory::Numeric
    } else if expanded.chars().all(|ch| ch == 'A') {
        PicCategory::Alphabetic
    } else {
        PicCategory::Alphanumeric
    };
    spec.signed = compact.contains('S')
        || compact.contains('+')
        || (compact.contains('-') && spec.category == PicCategory::NumericEdited);

    let mut before_decimal = true;
    let mut display_len = 0usize;
    let mut integer_digits = 0u32;
    let mut fractional_digits = 0u32;
    let mut p_scaling = 0i32;
    for ch in expanded.chars() {
        match ch {
            '9' | 'Z' | '*' => {
                if before_decimal {
                    integer_digits += 1;
                } else {
                    fractional_digits += 1;
                }
                display_len += 1;
            }
            'X' | 'A' => {
                display_len += 1;
            }
            'V' => {
                before_decimal = false;
            }
            '.' => {
                if spec.category == PicCategory::NumericEdited {
                    before_decimal = false;
                }
                display_len += 1;
            }
            'P' => {
                if before_decimal {
                    p_scaling += 1;
                } else {
                    p_scaling -= 1;
                }
            }
            ',' | '/' | 'B' | '+' | '-' | '$' | '0' => {
                display_len += 1;
            }
            _ => {}
        }
    }
    if spec.category != PicCategory::NumericEdited {
        display_len = match spec.category {
            PicCategory::Numeric => (integer_digits + fractional_digits) as usize,
            PicCategory::Alphanumeric | PicCategory::Alphabetic | PicCategory::NumericEdited => {
                display_len
            }
        };
    }
    spec.integer_digits = integer_digits;
    spec.fractional_digits = fractional_digits;
    spec.total_digits = integer_digits + fractional_digits;
    spec.scale = fractional_digits as i32 + p_scaling;
    spec.display_len = display_len.max(1);
    if spec.category == PicCategory::NumericEdited {
        spec.edited_pattern = Some(compact);
    }
    spec
}

fn expand_pic(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        out.push(ch);
        if i + 1 < chars.len() && chars[i + 1] == '(' {
            let mut j = i + 2;
            let mut digits = String::new();
            while j < chars.len() && chars[j].is_ascii_digit() {
                digits.push(chars[j]);
                j += 1;
            }
            if j < chars.len() && chars[j] == ')' {
                if let Ok(count) = digits.parse::<usize>() {
                    for _ in 1..count {
                        out.push(ch);
                    }
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

pub fn storage_len(pic: Option<&PicSpec>, usage: Usage) -> usize {
    match usage {
        Usage::Pointer | Usage::Index => 4,
        Usage::Comp3 => {
            let digits = pic.map(|pic| pic.total_digits).unwrap_or(1).max(1) as usize;
            digits / 2 + 1
        }
        Usage::Binary | Usage::Comp5 => {
            let digits = pic.map(|pic| pic.total_digits).unwrap_or(1).max(1);
            match digits {
                1..=4 => 2,
                5..=9 => 4,
                _ => 8,
            }
        }
        Usage::Display => {
            let mut len = pic.map(|pic| pic.display_len).unwrap_or(1);
            if pic.is_some_and(|pic| pic.signed && pic.sign_separate) {
                len += 1;
            }
            len.max(1)
        }
    }
}

fn compute_offsets(layout: &mut Layout) {
    let roots: Vec<usize> = layout
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.parent.is_none() && item.level != 88 && item.level != 66)
        .map(|(index, _)| index)
        .collect();
    for root in roots {
        let usage = layout.items[root].usage.unwrap_or(Usage::Display);
        compute_item(layout, root, 0, usage);
    }
}

fn compute_item(layout: &mut Layout, index: usize, offset: usize, inherited_usage: Usage) -> usize {
    let usage = layout.items[index].usage.unwrap_or(inherited_usage);
    layout.items[index].effective_usage = usage;
    layout.items[index].byte_offset = offset;

    let children = layout.items[index].children.clone();
    let element_len = if children.is_empty() {
        storage_len(layout.items[index].pic.as_ref(), usage)
    } else {
        let mut cursor = offset;
        let mut max_end = offset;
        for child in children {
            let child_start = if let Some(target) = layout.items[child].redefines.clone() {
                layout.items[index]
                    .children
                    .iter()
                    .copied()
                    .filter(|sibling| *sibling < child)
                    .find(|sibling| layout.items[*sibling].name == target)
                    .map(|sibling| layout.items[sibling].byte_offset)
                    .unwrap_or(cursor)
            } else {
                cursor
            };
            compute_item(layout, child, child_start, usage);
            let child_end = layout.items[child].byte_offset + layout.items[child].byte_length;
            max_end = max_end.max(child_end);
            cursor = cursor.max(child_end);
        }
        max_end.saturating_sub(offset)
    };

    let occurs = layout.items[index].occurs.max(1) as usize;
    layout.items[index].element_byte_len = element_len;
    layout.items[index].stride = element_len;
    layout.items[index].byte_length = element_len.saturating_mul(occurs);
    layout.items[index].byte_length
}
