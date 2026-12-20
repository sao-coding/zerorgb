//! Length-prefixed stdin/stdout IPC protocol for `zerorgb-html-renderer`.
//!
//! Frame wire format: `[u32_le json_len][json_bytes][u32_le bin_len][bin_bytes]`.
//! JSON carries control metadata; `bin_bytes` carries raw upright `w * h * 4` RGBA pixels on
//! render responses without base64 or JSON array overhead.

use crate::context::TemplateContext;
use crate::error::Diagnostic;
use crate::renderer::{AnimationPlan, UsedVars};
use crate::widget::WidgetPackage;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

/// Current IPC protocol version checked during `hello`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum JSON header size per IPC frame (8 MB).
pub const MAX_FRAME_JSON_BYTES: usize = 8 * 1024 * 1024;
/// Maximum binary payload size per IPC frame (64 MB: up to 4096x4096x4 RGBA).
pub const MAX_FRAME_BIN_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RendererRequest {
    Hello {
        protocol_version: u32,
    },
    LoadWidget {
        widget: Box<WidgetPackage>,
        width: u32,
        height: u32,
        round: bool,
        fps: u32,
    },
    Render {
        handle: u64,
        ctx: Box<TemplateContext>,
        t_ms: u64,
        width: u32,
        height: u32,
    },
    Check {
        widget: Box<WidgetPackage>,
        ctx: Box<TemplateContext>,
        t_ms: u64,
        fps: u32,
    },
    UnloadWidget {
        handle: u64,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum RendererResponse {
    HelloAck {
        protocol_version: u32,
        renderer_version: String,
    },
    LoadWidgetAck {
        handle: u64,
        used_vars: UsedVars,
        animation_plan: AnimationPlan,
        effective_fps: u32,
    },
    RenderAck {
        width: u32,
        height: u32,
        render_ms: f64,
        animation_plan: AnimationPlan,
        diagnostics: Vec<Diagnostic>,
    },
    CheckAck {
        ok: bool,
        width: u32,
        height: u32,
        render_ms: Option<f64>,
        animation_plan: AnimationPlan,
        diagnostics: Vec<Diagnostic>,
        error: Option<String>,
        error_line: Option<usize>,
    },
    Ok,
    Error {
        code: String,
        message: String,
        line: Option<usize>,
    },
}

/// Writes a length-prefixed frame `[u32_le json_len][json][u32_le bin_len][bin]`.
pub fn write_frame<W: Write, T: Serialize>(
    writer: &mut W,
    header: &T,
    bin: &[u8],
) -> io::Result<()> {
    let json = serde_json::to_vec(header)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    if json.len() > MAX_FRAME_JSON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC JSON header too large",
        ));
    }
    if bin.len() > MAX_FRAME_BIN_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC binary payload too large",
        ));
    }
    let json_len = (json.len() as u32).to_le_bytes();
    let bin_len = (bin.len() as u32).to_le_bytes();
    writer.write_all(&json_len)?;
    writer.write_all(&json)?;
    writer.write_all(&bin_len)?;
    if !bin.is_empty() {
        writer.write_all(bin)?;
    }
    writer.flush()
}

/// Reads a length-prefixed frame `[u32_le json_len][json][u32_le bin_len][bin]`.
/// Returns `Ok(None)` on clean EOF before the frame header.
pub fn read_frame<R: Read, T: for<'de> Deserialize<'de>>(
    reader: &mut R,
) -> io::Result<Option<(T, Vec<u8>)>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let json_len = u32::from_le_bytes(len_buf) as usize;
    if json_len > MAX_FRAME_JSON_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("IPC JSON header exceeds limit ({json_len} bytes)"),
        ));
    }
    let mut json_buf = vec![0u8; json_len];
    reader.read_exact(&mut json_buf)?;
    let header: T = serde_json::from_slice(&json_buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;

    reader.read_exact(&mut len_buf)?;
    let bin_len = u32::from_le_bytes(len_buf) as usize;
    if bin_len > MAX_FRAME_BIN_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("IPC binary payload exceeds limit ({bin_len} bytes)"),
        ));
    }
    let mut bin_buf = vec![0u8; bin_len];
    if bin_len > 0 {
        reader.read_exact(&mut bin_buf)?;
    }
    Ok(Some((header, bin_buf)))
}
