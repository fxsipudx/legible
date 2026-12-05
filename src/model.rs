use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Fixed,
    Free,
}

impl SourceFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceFormat::Fixed => "fixed",
            SourceFormat::Free => "free",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourceLine {
    pub file: Arc<str>,
    pub line: usize,
    pub text: Arc<str>,
    pub base_col: usize,
}

#[derive(Debug, Clone)]
pub struct CopyEvent {
    pub name: String,
    pub origin_file: String,
    pub line: usize,
    pub status: String,
    pub resolved_path: Option<String>,
    pub depth: usize,
}

#[derive(Debug, Clone)]
pub struct EvidenceLine {
    pub file: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ExpandedSource {
    pub lines: Vec<SourceLine>,
    pub evidence_lines: Vec<EvidenceLine>,
    pub copies: Vec<CopyEvent>,
    pub diagnostics: Vec<Diagnostic>,
    pub source_format: SourceFormat,
    pub physical_lines: usize,
    pub bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Word,
    Number,
    StringLit,
    Punct,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub text: String,
    pub kind: TokenKind,
    pub file: Arc<str>,
    pub line: usize,
    pub line_index: usize,
    pub col: usize,
    pub first_in_line: bool,
}

#[derive(Debug, Clone)]
pub struct DataItem {
    pub name: String,
    pub level: u8,
    pub file: String,
    pub line: usize,
    pub parent: Option<String>,
    pub pic: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcKind {
    Section,
    Paragraph,
}

impl ProcKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ProcKind::Section => "section",
            ProcKind::Paragraph => "paragraph",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Perform,
    PerformThru,
    Goto,
}

impl RefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RefKind::Perform => "perform",
            RefKind::PerformThru => "perform-thru",
            RefKind::Goto => "goto",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcRef {
    pub kind: RefKind,
    pub target: String,
    pub qualifier: Option<String>,
    pub thru_target: Option<String>,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ExternalCall {
    pub target: String,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct Flow {
    pub op: String,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub file: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ProcNode {
    pub name: String,
    pub kind: ProcKind,
    pub file: String,
    pub line: usize,
    pub order: usize,
    pub start_token: usize,
    pub section: Option<String>,
    pub refs: Vec<ProcRef>,
    pub calls: Vec<ExternalCall>,
    pub flows: Vec<Flow>,
    pub terminal: Option<String>,
    pub unconditional_goto: bool,
    pub reach: u8,
}

impl ProcNode {
    pub fn reach_label(&self) -> &'static str {
        match self.reach {
            0 => "none",
            1 => "entry",
            2 => "performed",
            3 => "entry+performed",
            _ => "unknown",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: String,
    pub kind: String,
    pub file: String,
    pub line: usize,
    pub target: Option<String>,
    pub message: String,
}

impl Diagnostic {
    pub fn warn(
        kind: &str,
        file: &str,
        line: usize,
        target: Option<String>,
        message: String,
    ) -> Self {
        Self {
            severity: "warning".to_string(),
            kind: kind.to_string(),
            file: file.to_string(),
            line,
            target,
            message,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Program {
    pub evidence_lines: Vec<EvidenceLine>,
    pub program_id: String,
    pub path: PathBuf,
    pub source_format: SourceFormat,
    pub physical_lines: usize,
    pub expanded_lines: usize,
    pub bytes: usize,
    pub copies: Vec<CopyEvent>,
    pub data_items: Vec<DataItem>,
    pub procedures: Vec<ProcNode>,
    pub diagnostics: Vec<Diagnostic>,
    pub elapsed_us: u128,
}
