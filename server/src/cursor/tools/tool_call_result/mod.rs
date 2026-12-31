//! Converts completed Tool work into canonical Tool results.
mod exec;
mod gate;
mod interaction;
mod local;
mod mcp;
mod mcp_state;
mod search;

use base64::Engine;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{
    cursor::protocol::proto::agent::v1 as pb,
    model::{ToolCall, ToolImageBlob, ToolImageReference, ToolResult},
    store::{BlobId, Store},
    Error, Result,
};

use super::runtime::now_ms;

pub(crate) use exec::{edit_failure, from_exec};
pub(crate) use interaction::{
    complete_generate_image, complete_web_fetch, complete_web_search, from_interaction,
};
pub(crate) use local::{local, subagents_disabled, todo_items};
pub(crate) use mcp::failure as mcp_failure;
pub(crate) use search::complete as semble;

#[derive(Clone, Debug)]
pub struct ToolCompletion {
    result: ToolResult,
    tool_call: pb::ToolCall,
    read_image: Option<ReadImage>,
    generated_image: Option<ReadImage>,
}

#[derive(Clone, Debug)]
pub(crate) struct ReadImage {
    pub(crate) data: Vec<u8>,
    pub(crate) mime_type: String,
    pub(crate) path: String,
}

impl ToolCompletion {
    pub fn result(&self) -> &ToolResult {
        &self.result
    }

    pub fn tool_call(&self) -> &pb::ToolCall {
        &self.tool_call
    }

    pub(super) fn with_read_image(mut self, image: Option<ReadImage>) -> Self {
        self.read_image = image;
        self
    }

    pub(crate) async fn resolve_read_image(
        &mut self,
        blobs: &crate::cursor::services::blob_sync::BlobSynchronizer,
    ) -> Result<Option<ReadImage>> {
        if let Some(image) = self.read_image.take() {
            return Ok(Some(image));
        }
        let Some(pb::tool_call::Tool::ReadToolCall(call)) = self.tool_call.tool.as_mut() else {
            return Ok(None);
        };
        let Some(pb::read_tool_result::Result::Success(success)) =
            call.result.as_mut().and_then(|item| item.result.as_mut())
        else {
            return Ok(None);
        };
        let Some(pb::read_tool_success::Output::DataBlobId(raw_id)) = &success.output else {
            return Ok(None);
        };
        let id = BlobId::from_bytes(raw_id)?;
        let resolved = blobs
            .get_from_client(&id, std::time::Duration::from_secs(5))
            .await;
        let image = match resolved {
            Ok(Some(data)) => exec::image_mime_type(&data).map(|mime| ReadImage {
                data,
                mime_type: mime.into(),
                path: success.path.clone(),
            }),
            Ok(None) | Err(Error::Protocol(_)) => None,
            Err(error) => return Err(error),
        };
        if image.is_none() {
            self.result.content =
                "The image attachment was not available. Please read it again.".into();
            success.output = Some(pb::read_tool_success::Output::Content(
                self.result.content.clone(),
            ));
            tracing::warn!("Cursor image-only Read reference could not be resolved");
        }
        Ok(image)
    }

    pub(crate) async fn persist_mcp_images(&mut self, store: &Store) -> Result<()> {
        use pb::tool_call::Tool;
        if self.result.is_error {
            return Ok(());
        }
        let images: Vec<&[u8]> = match self.tool_call.tool.as_ref() {
            Some(Tool::McpToolCall(call)) => {
                let Some(pb::mcp_tool_result::Result::Success(success)) =
                    call.result.as_ref().and_then(|item| item.result.as_ref())
                else {
                    return Ok(());
                };
                success
                    .content
                    .iter()
                    .filter_map(|item| match &item.content {
                        Some(pb::mcp_tool_result_content_item::Content::Image(image)) => {
                            Some(image.data.as_slice())
                        }
                        _ => None,
                    })
                    .collect()
            }
            Some(Tool::ReadMcpResourceToolCall(call)) => {
                let Some(pb::read_mcp_resource_exec_result::Result::Success(success)) =
                    call.result.as_ref().and_then(|item| item.result.as_ref())
                else {
                    return Ok(());
                };
                let Some(pb::read_mcp_resource_success::Content::Blob(data)) = &success.content
                else {
                    return Ok(());
                };
                vec![data.as_slice()]
            }
            _ => return Ok(()),
        };
        let mut reference: Option<ToolImageReference> = None;
        for data in images {
            let Some(mime) = exec::image_mime_type(data) else {
                continue;
            };
            let blob_id = store.put_blob(data, &[]).await?.to_base64();
            if let Some(image) = &mut reference {
                image.additional.push(ToolImageBlob {
                    blob_id,
                    mime_type: mime.into(),
                });
            } else {
                reference = Some(ToolImageReference {
                    blob_id,
                    mime_type: mime.into(),
                    path: String::new(),
                    additional: Vec::new(),
                });
            }
        }
        self.result.image = reference;
        Ok(())
    }

    pub(crate) fn persist_read_image(&mut self, blob_id: &BlobId, image: &ReadImage) -> Result<()> {
        self.result.content = format!("Read image file: {}", image.path);
        self.result.image = Some(ToolImageReference {
            blob_id: blob_id.to_base64(),
            mime_type: image.mime_type.clone(),
            path: image.path.clone(),
            additional: Vec::new(),
        });
        let Some(pb::tool_call::Tool::ReadToolCall(call)) = self.tool_call.tool.as_mut() else {
            return Err(Error::Protocol(
                "Read image completion has no Read tool state".into(),
            ));
        };
        let Some(pb::read_tool_result::Result::Success(success)) = call
            .result
            .as_mut()
            .and_then(|result| result.result.as_mut())
        else {
            return Err(Error::Protocol(
                "Read image completion has no success state".into(),
            ));
        };
        if let Some(args) = &mut call.args {
            if !image.path.is_empty() {
                args.path.clone_from(&image.path);
            }
        }
        success.is_empty = false;
        success.output = Some(pb::read_tool_success::Output::DataBlobId(
            blob_id.as_bytes().to_vec(),
        ));
        Ok(())
    }

    pub(crate) fn new(
        call: &ToolCall,
        started_at_ms: u64,
        mut result: ToolResult,
        mut tool: pb::tool_call::Tool,
    ) -> Self {
        // Apply the model-visible size gate once, at the tool completion
        // boundary. Canonical history and every provider projection then
        // carry the same bounded result without reprocessing it.
        gate::tool_completion(&call.name, &mut tool, &mut result.content);
        let completed_at_ms = now_ms();
        tracing::info!(
            call_id = %call.call_id,
            tool = %call.name,
            is_error = result.is_error,
            elapsed_ms = completed_at_ms.saturating_sub(started_at_ms),
            result_bytes = result.content.len(),
            "Cursor diagnostic: tool completed"
        );
        Self {
            result,
            tool_call: pb::ToolCall {
                tool_call_id: Some(call.call_id.clone()),
                started_at_ms: Some(started_at_ms),
                completed_at_ms: Some(completed_at_ms),
                tool: Some(tool),
                hook_additional_contexts: Vec::new(),
            },
            read_image: None,
            generated_image: None,
        }
    }

    pub(crate) fn with_generated_image(mut self, image: ReadImage) -> Self {
        self.generated_image = Some(image);
        self
    }

    pub(crate) fn take_generated_image(&mut self) -> Option<ReadImage> {
        self.generated_image.take()
    }

    pub(crate) fn persist_generated_image(
        &mut self,
        blob_id: &BlobId,
        image: &ReadImage,
    ) -> Result<()> {
        self.result.content = if image.path.is_empty() {
            "Generated image.".into()
        } else {
            format!(
                "Successfully generated image at: {}\nAlways use this absolute path when referring to the image. Do not repeat this image as a Markdown reference; it is already displayed to the user.",
                image.path
            )
        };
        self.result.image = Some(ToolImageReference {
            blob_id: blob_id.to_base64(),
            mime_type: image.mime_type.clone(),
            path: image.path.clone(),
            additional: Vec::new(),
        });
        let Some(pb::tool_call::Tool::GenerateImageToolCall(call)) = self.tool_call.tool.as_mut()
        else {
            return Err(Error::Protocol(
                "generated image completion has no GenerateImage state".into(),
            ));
        };
        let data_url = format!(
            "data:{};base64,{}",
            image.mime_type,
            base64::engine::general_purpose::STANDARD.encode(&image.data)
        );
        call.result = Some(pb::GenerateImageResult {
            result: Some(pb::generate_image_result::Result::Success(
                pb::GenerateImageSuccess {
                    file_path: image.path.clone(),
                    image_data: data_url,
                },
            )),
        });
        Ok(())
    }

    pub(super) fn from_rendered(
        call: &ToolCall,
        started_at_ms: u64,
        output: String,
        is_error: bool,
        rendered: pb::ToolCall,
    ) -> Result<Self> {
        let tool = rendered.tool.ok_or_else(|| {
            Error::Protocol(format!("tool {} has no Cursor representation", call.name))
        })?;
        Ok(Self::new(
            call,
            started_at_ms,
            ToolResult {
                call_id: call.call_id.clone(),
                content: output,
                is_error,
                image: None,
            },
            tool,
        ))
    }
}

#[derive(Clone)]
pub struct ToolResultSender(mpsc::UnboundedSender<Result<ToolCompletion>>);
pub struct ToolResultReceiver(mpsc::UnboundedReceiver<Result<ToolCompletion>>);

pub fn tool_result_channel() -> (ToolResultSender, ToolResultReceiver) {
    let (sender, receiver) = mpsc::unbounded_channel();
    (ToolResultSender(sender), ToolResultReceiver(receiver))
}

impl ToolResultSender {
    pub fn send(&self, result: ToolCompletion) {
        let _ = self.0.send(Ok(result));
    }

    pub fn send_error(&self, error: Error) {
        let _ = self.0.send(Err(error));
    }
}

impl ToolResultReceiver {
    pub async fn recv(&mut self) -> Option<Result<ToolCompletion>> {
        self.0.recv().await
    }
}

pub(super) fn prost_json(value: &prost_types::Value) -> Value {
    use prost_types::value::Kind;
    match value.kind.as_ref() {
        None | Some(Kind::NullValue(_)) => Value::Null,
        Some(Kind::NumberValue(value)) => serde_json::Number::from_f64(*value)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        Some(Kind::StringValue(value)) => Value::String(value.clone()),
        Some(Kind::BoolValue(value)) => Value::Bool(*value),
        Some(Kind::StructValue(value)) => Value::Object(
            value
                .fields
                .iter()
                .map(|(key, value)| (key.clone(), prost_json(value)))
                .collect(),
        ),
        Some(Kind::ListValue(value)) => Value::Array(value.values.iter().map(prost_json).collect()),
    }
}
