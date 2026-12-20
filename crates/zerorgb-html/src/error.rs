//! Error and diagnostic types for `zerorgb-html`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKind {
    Template,
    Css,
    Asset,
    Render,
}

/// A template, CSS, or asset diagnostic surfaced to the widget editor UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub message: String,
    pub line: Option<usize>,
    pub file: Option<String>,
}

#[derive(Debug, Error)]
pub enum HtmlError {
    #[error("widget not found: {0}")]
    NotFound(String),

    #[error("invalid widget: {0}")]
    InvalidWidget(String),

    #[error("unsafe path rejected: {0}")]
    UnsafePath(String),

    #[error("invalid zip package: {0}")]
    InvalidZip(String),

    #[error("template error{}: {message}", line.map(|l| format!(" at line {l}")).unwrap_or_default())]
    Template {
        message: String,
        line: Option<usize>,
    },

    #[error("template output exceeded {max} bytes")]
    OutputTooLarge { max: usize },

    #[error("render error: {0}")]
    Render(String),

    #[error("render timed out after {0} ms")]
    Timeout(u64),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

impl HtmlError {
    pub fn line(&self) -> Option<usize> {
        match self {
            Self::Template { line, .. } => *line,
            _ => None,
        }
    }

    pub fn to_diagnostic(&self, file: Option<&str>) -> Diagnostic {
        let kind = match self {
            Self::Template { .. } | Self::OutputTooLarge { .. } => DiagnosticKind::Template,
            Self::UnsafePath(_) | Self::InvalidWidget(_) | Self::InvalidZip(_) => {
                DiagnosticKind::Asset
            }
            _ => DiagnosticKind::Render,
        };
        Diagnostic {
            kind,
            message: self.to_string(),
            line: self.line(),
            file: file.map(str::to_owned),
        }
    }
}

pub type Result<T, E = HtmlError> = std::result::Result<T, E>;
