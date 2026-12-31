//! Renders command execution output for Cursor.
use serde_json::Value;

use crate::{cursor::protocol::proto::agent::v1 as pb, model::ToolCall, Error, Result};

pub(super) fn read(
    result: &pb::ReadResult,
    call: &ToolCall,
    args: Option<&pb::ReadToolArgs>,
    redacted: bool,
) -> Result<(pb::ReadToolResult, Option<super::ReadImage>)> {
    use pb::{
        read_result::Result as Input, read_success::Output, read_tool_success::Output as Rendered,
    };
    let mut image = None;
    let result = match result.result.as_ref() {
        Some(Input::Success(success)) => {
            let path = if success.path.is_empty() {
                args.map_or("", |args| args.path.as_str())
            } else {
                &success.path
            };
            let output = match success.output.as_ref() {
                Some(Output::Content(text)) => Some(Rendered::Content(text.clone())),
                _ if redacted
                    || success.redacted == Some(true)
                    || success.truncated
                    || success.range_applied =>
                {
                    None
                }
                Some(Output::Data(data)) => {
                    if let Some(mime) = super::image_mime_type(data) {
                        image = Some(super::ReadImage {
                            data: data.clone(),
                            mime_type: mime.into(),
                            path: path.into(),
                        });
                        None
                    } else {
                        Some(Rendered::Data(data.clone()))
                    }
                }
                None => success.output_blob_id.as_ref().and_then(|id| {
                    let extension = path.rsplit_once('.')?.1.to_ascii_lowercase();
                    (id.len() == 32
                        && matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp"))
                    .then(|| Rendered::DataBlobId(id.clone()))
                }),
            };
            pb::read_tool_result::Result::Success(pb::ReadToolSuccess {
                is_empty: match &output {
                    Some(Rendered::Content(text)) => text.is_empty(),
                    Some(Rendered::Data(data)) => data.is_empty(),
                    Some(_) => false,
                    None => image.is_none(),
                },
                exceeded_limit: success.truncated,
                total_lines: success.total_lines.max(0) as u32,
                file_size: success.file_size.max(0).min(u32::MAX as i64) as u32,
                path: path.into(),
                read_range: read_range(call),
                include_line_numbers: args.and_then(|args| args.include_line_numbers),
                output,
                ..Default::default()
            })
        }
        Some(Input::Error(value)) => error_read(&value.error),
        Some(Input::Rejected(value)) => error_read(&value.reason),
        Some(Input::FileNotFound(value)) => error_read(&format!("file not found: {}", value.path)),
        Some(Input::PermissionDenied(value)) => {
            error_read(&format!("permission denied: {}", value.path))
        }
        Some(Input::InvalidFile(value)) => error_read(&value.reason),
        None => return Err(missing("read")),
    };
    Ok((
        pb::ReadToolResult {
            result: Some(result),
        },
        image,
    ))
}

fn error_read(message: &str) -> pb::read_tool_result::Result {
    pb::read_tool_result::Result::Error(pb::ReadToolError {
        error_message: message.into(),
    })
}

fn read_range(call: &ToolCall) -> Option<pb::ReadRange> {
    let start_line = call
        .arguments
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let limit = call
        .arguments
        .get("limit")
        .and_then(Value::as_u64)
        .map(|value| value as u32)?;
    Some(pb::ReadRange {
        start_line,
        end_line: start_line.saturating_add(limit),
    })
}

pub(super) fn write(result: &pb::WriteResult) -> Result<pb::EditResult> {
    use pb::{edit_result::Result as Output, write_result::Result as Input};
    let result = match result.result.as_ref() {
        Some(Input::Success(success)) => Output::Success(pb::EditSuccess {
            path: success.path.clone(),
            after_full_file_content: success.file_content_after_write.clone().unwrap_or_default(),
            ..Default::default()
        }),
        Some(Input::PermissionDenied(value)) => {
            Output::WritePermissionDenied(pb::EditWritePermissionDenied {
                path: value.path.clone(),
                error: value.error.clone(),
                is_readonly: value.is_readonly,
            })
        }
        Some(Input::NoSpace(value)) => edit_error(&value.path, "no space left"),
        Some(Input::Error(value)) => edit_error(&value.path, &value.error),
        Some(Input::Rejected(value)) => Output::Rejected(pb::EditRejected {
            path: value.path.clone(),
            reason: value.reason.clone(),
        }),
        None => return Err(missing("write")),
    };
    Ok(pb::EditResult {
        result: Some(result),
    })
}

fn edit_error(path: &str, message: &str) -> pb::edit_result::Result {
    pb::edit_result::Result::Error(pb::EditError {
        path: path.into(),
        error: message.into(),
        model_visible_error: Some(message.into()),
    })
}

pub(super) fn diagnostics(result: &pb::DiagnosticsResult) -> Result<pb::ReadLintsToolResult> {
    use pb::{diagnostics_result::Result as Input, read_lints_tool_result::Result as Output};
    let result = match result.result.as_ref() {
        Some(Input::Success(success)) => {
            let diagnostics = success
                .diagnostics
                .iter()
                .map(|diagnostic| pb::DiagnosticItem {
                    severity: diagnostic.severity,
                    range: diagnostic.range.as_ref().map(|range| pb::DiagnosticRange {
                        start: range.start,
                        end: range.end,
                    }),
                    message: diagnostic.message.clone(),
                    source: diagnostic.source.clone(),
                    code: diagnostic.code.clone(),
                    is_stale: diagnostic.is_stale,
                })
                .collect::<Vec<_>>();
            Output::Success(pb::ReadLintsToolSuccess {
                file_diagnostics: vec![pb::FileDiagnostics {
                    path: success.path.clone(),
                    diagnostics_count: diagnostics.len() as i32,
                    diagnostics,
                }],
                total_files: 1,
                total_diagnostics: success.total_diagnostics,
            })
        }
        Some(Input::Error(value)) => lint_error(&value.error),
        Some(Input::Rejected(value)) => lint_error(&value.reason),
        Some(Input::FileNotFound(value)) => lint_error(&format!("file not found: {}", value.path)),
        Some(Input::PermissionDenied(value)) => {
            lint_error(&format!("permission denied: {}", value.path))
        }
        None => return Err(missing("diagnostics")),
    };
    Ok(pb::ReadLintsToolResult {
        result: Some(result),
    })
}

fn lint_error(message: &str) -> pb::read_lints_tool_result::Result {
    pb::read_lints_tool_result::Result::Error(pb::ReadLintsToolError {
        error_message: message.into(),
    })
}

pub(super) fn mcp(result: &pb::McpResult) -> Result<pb::McpToolResult> {
    use pb::{mcp_result::Result as Input, mcp_tool_result::Result as Output};
    let result = match result.result.as_ref() {
        Some(Input::Success(value)) => Output::Success(value.clone()),
        Some(Input::Error(value)) => mcp_error(&value.error),
        Some(Input::Rejected(value)) => Output::Rejected(value.clone()),
        Some(Input::PermissionDenied(value)) => Output::PermissionDenied(value.clone()),
        Some(Input::ToolNotFound(value)) => {
            mcp_error(&format!("MCP tool not found: {}", value.name))
        }
        Some(Input::ServerNotFound(value)) => {
            mcp_error(&format!("MCP server not found: {}", value.name))
        }
        Some(Input::Approved(_)) => {
            return Err(Error::Protocol("MCP approval is not terminal".into()))
        }
        None => return Err(missing("MCP")),
    };
    Ok(pb::McpToolResult {
        result: Some(result),
    })
}

fn mcp_error(message: &str) -> pb::mcp_tool_result::Result {
    pb::mcp_tool_result::Result::Error(pb::McpToolError {
        error: message.into(),
        read_tool_def_reminder: String::new(),
    })
}

pub(super) fn task(
    result: &pb::SubagentResult,
    call: &crate::model::ToolCall,
    started_at_ms: u64,
) -> Result<pb::TaskResult> {
    use pb::{subagent_result::Result as Input, task_result::Result as Output};
    let result = match result.result.as_ref() {
        Some(Input::Success(value)) => {
            let is_background = value.background_reason
                != pb::SubagentBackgroundReason::Unspecified as i32
                || call
                    .arguments
                    .get("run_in_background")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true);
            Output::Success(pb::TaskSuccess {
                agent_id: Some(value.agent_id.clone()),
                is_background,
                duration_ms: Some(
                    crate::cursor::tools::runtime::now_ms().saturating_sub(started_at_ms),
                ),
                result_suffix: value.final_message.clone(),
                background_reason: value.background_reason,
                transcript_path: value.transcript_path.clone(),
                ..Default::default()
            })
        }
        Some(Input::Error(value)) => Output::Error(pb::TaskError {
            error: value.error.clone(),
        }),
        None => return Err(missing("subagent")),
    };
    Ok(pb::TaskResult {
        result: Some(result),
    })
}

pub(super) fn glob(result: &pb::GrepResult) -> Result<pb::GlobToolResult> {
    use pb::{glob_tool_result::Result as Output, grep_result::Result as Input};
    let result = match result.result.as_ref() {
        Some(Input::Success(success)) => {
            let files = success
                .active_editor_result
                .iter()
                .chain(success.workspace_results.values())
                .find_map(|result| match result.result.as_ref() {
                    Some(pb::grep_union_result::Result::Files(files)) => Some(files),
                    _ => None,
                });
            Output::Success(pb::GlobToolSuccess {
                pattern: success.pattern.clone(),
                path: success.path.clone(),
                files: files.map(|value| value.files.clone()).unwrap_or_default(),
                total_files: files.map_or(0, |value| value.total_files),
                client_truncated: files.is_some_and(|value| value.client_truncated),
                ripgrep_truncated: files.is_some_and(|value| value.ripgrep_truncated),
            })
        }
        Some(Input::Error(value)) => Output::Error(pb::GlobToolError {
            error: value.error.clone(),
        }),
        None => return Err(missing("glob")),
    };
    Ok(pb::GlobToolResult {
        result: Some(result),
    })
}

fn missing(name: &str) -> Error {
    Error::Protocol(format!("{name} returned no result"))
}
