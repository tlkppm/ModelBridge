use cursor_server::cursor::protocol::proto::aiserver::v1 as ai;
use prost::Message;
use prost_types::value::Kind;
use serde_json::{Map, Number, Value};

use crate::frames::{gunzip_limited, zstd_decode_limited};

pub fn bidi_append_payload(req: &ai::BidiAppendRequest) -> Result<(String, Vec<u8>), String> {
    let request_id = req
        .request_id
        .as_ref()
        .map(|id| id.request_id.clone())
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "BidiAppend request_id is empty".to_string())?;
    let bytes = if !req.data_binary.is_empty() {
        req.data_binary.clone()
    } else if !req.data.is_empty() {
        hex::decode(&req.data).map_err(|e| format!("invalid BidiAppend hex: {e}"))?
    } else {
        Vec::new()
    };
    Ok((request_id, bytes))
}

pub const ROLE_USER: i32 = 1;
pub const ROLE_ASSISTANT: i32 = 2;
pub const ROLE_TOOL: i32 = 3;
pub const ROLE_SYSTEM: i32 = 4;

pub const ENCODING_ZSTD: i32 = 1;
pub const ENCODING_GZIP: i32 = 2;

pub const PURPOSE_UNSPECIFIED: i32 = 0;
pub const PURPOSE_CONTEXT_SUMMARIZATION: i32 = 1;

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceClientMessage {
    #[prost(message, optional, tag = "1")]
    pub run_request: Option<RunInferenceRunRequest>,
    #[prost(message, optional, tag = "2")]
    pub invoke_model: Option<RunInferenceInvokeModel>,
    #[prost(message, optional, tag = "7")]
    pub run_request_log: Option<RunInferenceRunRequestLog>,
    #[prost(message, optional, tag = "11")]
    pub delta_base_seed: Option<RunInferenceDeltaBaseSeed>,
    #[prost(uint64, tag = "100")]
    pub append_seq: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceRunRequest {
    #[prost(string, tag = "1")]
    pub conversation_id: String,
    #[prost(message, optional, tag = "3")]
    pub requested_model: Option<InferenceRequestedModel>,
    #[prost(string, optional, tag = "5")]
    pub agent_mode: Option<String>,
    #[prost(string, optional, tag = "6")]
    pub subagent_type_name: Option<String>,
    #[prost(bool, optional, tag = "9")]
    pub is_summarize_action: Option<bool>,
    #[prost(string, optional, tag = "16")]
    pub turn_agent_mode: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceRunRequestLog {
    #[prost(bytes = "vec", tag = "1")]
    pub agent_run_request: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceInvokeModel {
    #[prost(string, tag = "1")]
    pub invocation_id: String,
    #[prost(message, optional, tag = "2")]
    pub request: Option<InferenceStreamRequest>,
    #[prost(int32, tag = "3")]
    pub purpose: i32,
    #[prost(message, optional, tag = "5")]
    pub delta_base: Option<RunInferenceDeltaBase>,
    #[prost(message, optional, tag = "7")]
    pub compressed_request: Option<RunInferenceCompressedRequest>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceDeltaBase {
    #[prost(string, tag = "1")]
    pub invocation_id: String,
    #[prost(uint32, tag = "2")]
    pub message_count: u32,
    #[prost(bool, tag = "4")]
    pub reuse_tools: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceDeltaBaseSeed {
    #[prost(string, tag = "1")]
    pub invocation_id: String,
    #[prost(message, optional, tag = "2")]
    pub request: Option<InferenceStreamRequest>,
    #[prost(message, optional, tag = "3")]
    pub compressed_request: Option<RunInferenceCompressedRequest>,
}

#[derive(Clone, PartialEq, Message)]
pub struct RunInferenceCompressedRequest {
    #[prost(int32, tag = "1")]
    pub encoding: i32,
    #[prost(uint32, tag = "2")]
    pub decoded_size: u32,
    #[prost(bytes = "vec", tag = "3")]
    pub data: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceStreamRequest {
    #[prost(message, repeated, tag = "1")]
    pub messages: Vec<InferenceCoreMessage>,
    #[prost(message, repeated, tag = "2")]
    pub tools: Vec<InferenceAgentTool>,
    #[prost(message, repeated, tag = "3")]
    pub provider_defined_tools: Vec<InferenceNamedProviderDefinedTool>,
    #[prost(string, optional, tag = "5")]
    pub model_id: Option<String>,
    #[prost(string, optional, tag = "6")]
    pub invocation_id: Option<String>,
    #[prost(message, optional, tag = "7")]
    pub requested_model: Option<InferenceRequestedModel>,
    #[prost(string, optional, tag = "8")]
    pub conversation_id: Option<String>,
    #[prost(string, repeated, tag = "9")]
    pub accepted_unadvertised_tool_names: Vec<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceRequestedModel {
    #[prost(string, tag = "1")]
    pub model_id: String,
    #[prost(bool, tag = "2")]
    pub max_mode: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceCoreMessage {
    #[prost(int32, tag = "1")]
    pub role: i32,
    #[prost(string, optional, tag = "2")]
    pub text: Option<String>,
    #[prost(message, optional, tag = "3")]
    pub parts: Option<InferenceContentParts>,
    #[prost(string, optional, tag = "11")]
    pub cursor_inference_reason: Option<String>,
    #[prost(string, optional, tag = "12")]
    pub cursor_feature_type: Option<String>,
    #[prost(bool, optional, tag = "13")]
    pub cursor_is_summary: Option<bool>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceContentParts {
    #[prost(message, repeated, tag = "1")]
    pub parts: Vec<InferenceContentPart>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceContentPart {
    #[prost(message, optional, tag = "1")]
    pub text: Option<InferenceTextPart>,
    #[prost(message, optional, tag = "2")]
    pub image: Option<InferenceImagePart>,
    #[prost(message, optional, tag = "3")]
    pub file: Option<InferenceFilePart>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceTextPart {
    #[prost(string, tag = "1")]
    pub text: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceImagePart {
    #[prost(string, tag = "1")]
    pub data: String,
    #[prost(string, optional, tag = "2")]
    pub mime_type: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceFilePart {
    #[prost(string, tag = "1")]
    pub data: String,
    #[prost(string, tag = "2")]
    pub media_type: String,
    #[prost(string, optional, tag = "3")]
    pub filename: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceAgentTool {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub description: String,
    #[prost(message, optional, tag = "3")]
    pub parameters: Option<prost_types::Struct>,
    #[prost(message, optional, tag = "4")]
    pub custom_tool_format: Option<InferenceCustomToolFormat>,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceCustomToolFormat {
    #[prost(string, tag = "1")]
    pub format_type: String,
    #[prost(string, tag = "2")]
    pub definition: String,
    #[prost(string, tag = "3")]
    pub syntax: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct InferenceNamedProviderDefinedTool {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(string, tag = "2")]
    pub id: String,
    #[prost(string, tag = "3")]
    pub tool_type: String,
    #[prost(message, optional, tag = "4")]
    pub options: Option<prost_types::Struct>,
}

pub fn looks_like_inference_client_message(msg: &RunInferenceClientMessage) -> bool {
    if let Some(inv) = &msg.invoke_model {
        if !inv.invocation_id.is_empty()
            && (inv.request.is_some() || inv.compressed_request.is_some())
        {
            return true;
        }
    }
    if let Some(seed) = &msg.delta_base_seed {
        if !seed.invocation_id.is_empty()
            && (seed.request.is_some() || seed.compressed_request.is_some())
        {
            return true;
        }
    }
    if let Some(log) = &msg.run_request_log {
        if !log.agent_run_request.is_empty() {
            return true;
        }
    }
    if let Some(req) = &msg.run_request {
        if uuid::Uuid::parse_str(&req.conversation_id).is_ok() {
            return true;
        }
    }
    false
}

pub fn decode_stream_request(
    direct: Option<&InferenceStreamRequest>,
    compressed: Option<&RunInferenceCompressedRequest>,
) -> Result<Option<InferenceStreamRequest>, String> {
    if let Some(req) = direct {
        if !req.messages.is_empty() || !req.tools.is_empty() || req.model_id.is_some() {
            return Ok(Some(req.clone()));
        }
    }
    let Some(comp) = compressed else {
        return Ok(direct.cloned());
    };
    if comp.data.is_empty() {
        return Ok(direct.cloned());
    }
    let raw = match comp.encoding {
        ENCODING_ZSTD => zstd_decode_limited(&comp.data)?,
        ENCODING_GZIP => gunzip_limited(&comp.data)?,
        other => {
            if let Ok(decoded) = zstd_decode_limited(&comp.data) {
                decoded
            } else if let Ok(decoded) = gunzip_limited(&comp.data) {
                decoded
            } else {
                return Err(format!("unsupported RunInferenceRequestEncoding: {other}"));
            }
        }
    };
    let req = InferenceStreamRequest::decode(raw.as_slice())
        .map_err(|e| format!("decode decompressed InferenceStreamRequest failed: {e}"))?;
    Ok(Some(req))
}

pub fn core_message_role_name(role: i32) -> &'static str {
    match role {
        ROLE_USER => "user",
        ROLE_ASSISTANT => "assistant",
        ROLE_TOOL => "tool",
        ROLE_SYSTEM => "system",
        _ => "unspecified",
    }
}

pub fn core_message_text(msg: &InferenceCoreMessage) -> String {
    if let Some(text) = &msg.text {
        return text.clone();
    }
    let mut joined = String::new();
    if let Some(parts) = &msg.parts {
        for part in &parts.parts {
            if let Some(text_part) = &part.text {
                joined.push_str(&text_part.text);
            }
        }
    }
    joined
}

pub fn core_message_redacted_json(msg: &InferenceCoreMessage) -> Value {
    let mut obj = Map::new();
    obj.insert(
        "role".into(),
        Value::String(core_message_role_name(msg.role).into()),
    );
    if let Some(reason) = &msg.cursor_inference_reason {
        obj.insert(
            "cursor_inference_reason".into(),
            Value::String(reason.clone()),
        );
    }
    if let Some(feature) = &msg.cursor_feature_type {
        obj.insert("cursor_feature_type".into(), Value::String(feature.clone()));
    }
    if let Some(is_summary) = msg.cursor_is_summary {
        obj.insert("cursor_is_summary".into(), Value::Bool(is_summary));
    }
    if let Some(text) = &msg.text {
        obj.insert("content".into(), Value::String(text.clone()));
    } else if let Some(parts) = &msg.parts {
        let mut rendered = Vec::new();
        for part in &parts.parts {
            if let Some(text_part) = &part.text {
                rendered.push(serde_json::json!({
                    "type": "text",
                    "text": text_part.text,
                }));
            } else if let Some(img) = &part.image {
                rendered.push(serde_json::json!({
                    "type": "image",
                    "mime_type": img.mime_type,
                    "data": format!("[REDACTED_IMAGE_DATA:{} chars]", img.data.len()),
                }));
            } else if let Some(file) = &part.file {
                rendered.push(serde_json::json!({
                    "type": "file",
                    "media_type": file.media_type,
                    "filename": file.filename,
                    "data": format!("[REDACTED_FILE_DATA:{} chars]", file.data.len()),
                }));
            }
        }
        obj.insert("content".into(), Value::Array(rendered));
    }
    Value::Object(obj)
}

pub fn agent_tool_to_json(tool: &InferenceAgentTool) -> Value {
    let parameters = tool
        .parameters
        .as_ref()
        .map(prost_struct_to_json)
        .unwrap_or_else(|| serde_json::json!({"type": "object", "properties": {}}));
    let mut func = Map::new();
    func.insert("name".into(), Value::String(tool.name.clone()));
    func.insert(
        "description".into(),
        Value::String(tool.description.clone()),
    );
    func.insert("parameters".into(), parameters);
    if let Some(fmt) = &tool.custom_tool_format {
        func.insert(
            "custom_tool_format".into(),
            serde_json::json!({
                "type": fmt.format_type,
                "definition": fmt.definition,
                "syntax": fmt.syntax,
            }),
        );
    }
    serde_json::json!({
        "type": "function",
        "function": Value::Object(func),
    })
}

pub fn provider_tool_to_json(tool: &InferenceNamedProviderDefinedTool) -> Value {
    serde_json::json!({
        "name": tool.name,
        "id": tool.id,
        "type": tool.tool_type,
        "options": tool.options.as_ref().map(prost_struct_to_json),
    })
}

pub fn prost_struct_to_json(st: &prost_types::Struct) -> Value {
    let mut map = Map::with_capacity(st.fields.len());
    for (k, v) in &st.fields {
        map.insert(k.clone(), prost_value_to_json(v));
    }
    Value::Object(map)
}

fn prost_value_to_json(val: &prost_types::Value) -> Value {
    match val.kind.as_ref() {
        Some(Kind::NullValue(_)) | None => Value::Null,
        Some(Kind::NumberValue(n)) => {
            if n.fract() == 0.0 && *n >= (i64::MIN as f64) && *n <= (i64::MAX as f64) {
                Value::Number(Number::from(*n as i64))
            } else {
                Number::from_f64(*n)
                    .map(Value::Number)
                    .unwrap_or(Value::Null)
            }
        }
        Some(Kind::StringValue(s)) => Value::String(s.clone()),
        Some(Kind::BoolValue(b)) => Value::Bool(*b),
        Some(Kind::StructValue(s)) => prost_struct_to_json(s),
        Some(Kind::ListValue(l)) => {
            Value::Array(l.values.iter().map(prost_value_to_json).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn decodes_zstd_compressed_inference_request_and_tool_schema() {
        let mut fields = BTreeMap::new();
        fields.insert(
            "type".to_string(),
            prost_types::Value {
                kind: Some(Kind::StringValue("object".into())),
            },
        );
        let stream_req = InferenceStreamRequest {
            messages: vec![InferenceCoreMessage {
                role: ROLE_SYSTEM,
                text: Some("You are powered by Claude 5. You operate in Cursor.".into()),
                ..Default::default()
            }],
            tools: vec![InferenceAgentTool {
                name: "Read".into(),
                description: "Reads a file".into(),
                parameters: Some(prost_types::Struct { fields }),
                custom_tool_format: None,
            }],
            model_id: Some("claude-5".into()),
            conversation_id: Some("conv-z".into()),
            ..Default::default()
        };
        let compressed =
            zstd::stream::encode_all(stream_req.encode_to_vec().as_slice(), 3).unwrap();
        let wrapper = RunInferenceCompressedRequest {
            encoding: ENCODING_ZSTD,
            decoded_size: stream_req.encode_to_vec().len() as u32,
            data: compressed,
        };
        let decoded = decode_stream_request(None, Some(&wrapper))
            .unwrap()
            .expect("decoded");
        assert_eq!(decoded.messages.len(), 1);
        assert_eq!(decoded.tools.len(), 1);
        let tool_json = agent_tool_to_json(&decoded.tools[0]);
        assert_eq!(tool_json["function"]["name"], "Read");
        assert_eq!(tool_json["function"]["description"], "Reads a file");
        assert_eq!(tool_json["function"]["parameters"]["type"], "object");
    }
}
