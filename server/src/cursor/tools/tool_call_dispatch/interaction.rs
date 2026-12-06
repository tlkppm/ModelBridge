//! Dispatches Tool calls that require Cursor user interaction.
//! Interaction query dispatch and approval continuation.

use std::time::Duration;

use crate::{
    cursor::{
        protocol::proto::agent::v1 as pb,
        services::images::{self, GeneratedImage, ReferenceImage, MAX_REFERENCE_IMAGES},
        tools::codec as interaction,
        transport::TransportHandle,
    },
    model::ToolCall,
    search::{WebFetch, WebSearch},
    store::Store,
    Error, Result,
};

use super::{normalized, InteractionContinuation, ToolStart};
use crate::cursor::tools::{
    runtime::{now_ms, CursorToolRuntime, ExecContext, PendingInteraction},
    tool_call_result::{self as result, ToolResultSender},
};

const IMAGE_EXEC_TIMEOUT: Duration = Duration::from_secs(60);

pub(super) async fn start(
    runtime: &CursorToolRuntime,
    call: &ToolCall,
    context: &ExecContext,
) -> Result<ToolStart> {
    let id = runtime
        .reserve_interaction_with_context(call, context)
        .await?;
    Ok(ToolStart {
        messages: vec![interaction::tool_query(id, call)?],
        completion: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn resume(
    runtime: &CursorToolRuntime,
    transport: Option<TransportHandle>,
    results: &ToolResultSender,
    search: &WebSearch,
    fetch: &WebFetch,
    store: Option<Store>,
    pending: PendingInteraction,
    response: &pb::InteractionResponse,
) -> Result<InteractionContinuation> {
    if normalized(&pending.call.name) == "websearch"
        && matches!(
            response.result.as_ref(),
            Some(pb::interaction_response::Result::WebSearchRequestResponse(
                pb::WebSearchRequestResponse {
                    result: Some(pb::web_search_request_response::Result::Approved(_)),
                }
            ))
        )
    {
        start_web_search(results.clone(), search.clone(), pending)?;
        return Ok(InteractionContinuation::Pending);
    }
    if normalized(&pending.call.name) == "webfetch"
        && matches!(
            response.result.as_ref(),
            Some(pb::interaction_response::Result::WebFetchRequestResponse(
                pb::WebFetchRequestResponse {
                    result: Some(pb::web_fetch_request_response::Result::Approved(_)),
                }
            ))
        )
    {
        start_web_fetch(results.clone(), fetch.clone(), pending)?;
        return Ok(InteractionContinuation::Pending);
    }
    if normalized(&pending.call.name) == "generateimage" {
        if let Some(pb::interaction_response::Result::GenerateImageRequestResponse(
            pb::GenerateImageRequestResponse {
                result: Some(pb::generate_image_request_response::Result::Approved(approved)),
            },
        )) = response.result.as_ref()
        {
            return start_generate_image(
                runtime.clone(),
                transport,
                results.clone(),
                store,
                pending,
                approved.description.as_str(),
            )
            .await;
        }
    }
    Ok(InteractionContinuation::Completed(Box::new(
        result::from_interaction(pending, response)?,
    )))
}

fn start_web_fetch(
    results: ToolResultSender,
    fetch: WebFetch,
    pending: PendingInteraction,
) -> Result<()> {
    let url = pending
        .call
        .arguments
        .get("url")
        .and_then(serde_json::Value::as_str)
        .filter(|url| !url.trim().is_empty())
        .ok_or_else(|| Error::Protocol("WebFetch is missing url".into()))?
        .to_string();
    tokio::spawn(async move {
        let outcome = fetch.fetch(&url).await.map_err(|error| error.to_string());
        match result::complete_web_fetch(pending, outcome) {
            Ok(completion) => results.send(completion),
            Err(error) => results.send_error(error),
        }
    });
    Ok(())
}

async fn start_generate_image(
    runtime: CursorToolRuntime,
    transport: Option<TransportHandle>,
    results: ToolResultSender,
    store: Option<Store>,
    pending: PendingInteraction,
    approved_description: &str,
) -> Result<InteractionContinuation> {
    let description = match Some(approved_description.trim())
        .filter(|value| !value.is_empty())
        .or_else(|| {
            pending
                .call
                .arguments
                .get("description")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
        }) {
        Some(value) => value.to_owned(),
        None => {
            return Ok(InteractionContinuation::Completed(Box::new(
                result::complete_generate_image(
                    pending,
                    Err("GenerateImage is missing description".into()),
                )?,
            )));
        }
    };
    let filename = match pending.call.arguments.get("filename") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(value)) => {
            (!value.trim().is_empty()).then(|| value.trim().to_owned())
        }
        _ => {
            return Ok(InteractionContinuation::Completed(Box::new(
                result::complete_generate_image(
                    pending,
                    Err("GenerateImage filename must be a string".into()),
                )?,
            )));
        }
    };
    let reference_image_paths = match parse_reference_image_paths(&pending.call) {
        Ok(paths) => paths,
        Err(message) => {
            return Ok(InteractionContinuation::Completed(Box::new(
                result::complete_generate_image(pending, Err(message))?,
            )));
        }
    };
    let aspect_ratio = match pending.call.arguments.get("aspect_ratio") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(value)) => {
            (!value.trim().is_empty()).then(|| value.trim().to_owned())
        }
        _ => {
            return Ok(InteractionContinuation::Completed(Box::new(
                result::complete_generate_image(
                    pending,
                    Err("GenerateImage aspect_ratio must be a string".into()),
                )?,
            )));
        }
    };
    let Some(store) = store else {
        return Ok(InteractionContinuation::Completed(Box::new(
            result::complete_generate_image(
                pending,
                Err("GenerateImage requires application storage".into()),
            )?,
        )));
    };
    let Some(transport) = transport else {
        return Ok(InteractionContinuation::Completed(Box::new(
            result::complete_generate_image(
                pending,
                Err("GenerateImage requires an active Cursor session".into()),
            )?,
        )));
    };
    let cancel = runtime.async_cancel_token().await;
    tokio::spawn(async move {
        let disconnect = transport.disconnect_token();
        let outcome = tokio::select! {
            biased;
            _ = cancel.cancelled() => return,
            _ = disconnect.cancelled() => return,
            outcome = execute_generate_image(
                &runtime,
                &transport,
                &store,
                &pending,
                &description,
                filename.as_deref(),
                &reference_image_paths,
                aspect_ratio.as_deref(),
            ) => outcome,
        };
        if matches!(outcome, Err(Error::Cancelled))
            || cancel.is_cancelled()
            || disconnect.is_cancelled()
        {
            return;
        }
        match result::complete_generate_image(pending, outcome.map_err(image_tool_error_message)) {
            Ok(completion) => results.send(completion),
            Err(error) => results.send_error(error),
        }
    });
    Ok(InteractionContinuation::Pending)
}

fn image_tool_error_message(error: Error) -> String {
    match error {
        Error::Protocol(message) | Error::Config(message) => message,
        Error::Provider(failure) => failure.message,
        other => other.to_string(),
    }
}

fn parse_reference_image_paths(call: &ToolCall) -> std::result::Result<Vec<String>, String> {
    match call.arguments.get("reference_image_paths") {
        None | Some(serde_json::Value::Null) => Ok(Vec::new()),
        Some(serde_json::Value::Array(values)) => {
            let mut paths = Vec::with_capacity(values.len());
            for value in values {
                let Some(path) = value.as_str() else {
                    return Err(
                        "GenerateImage reference_image_paths must contain only strings".into(),
                    );
                };
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    paths.push(trimmed.to_owned());
                }
            }
            if paths.len() > MAX_REFERENCE_IMAGES {
                return Err(format!(
                    "GenerateImage supports at most {MAX_REFERENCE_IMAGES} reference images"
                ));
            }
            Ok(paths)
        }
        _ => Err("GenerateImage reference_image_paths must be an array".into()),
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_generate_image(
    runtime: &CursorToolRuntime,
    transport: &TransportHandle,
    store: &Store,
    pending: &PendingInteraction,
    description: &str,
    filename: Option<&str>,
    reference_image_paths: &[String],
    aspect_ratio: Option<&str>,
) -> Result<GeneratedImage> {
    let mut reference_images = Vec::with_capacity(reference_image_paths.len());
    for (index, path) in reference_image_paths.iter().enumerate() {
        let image = read_reference_image(runtime, transport, &pending.call, path, index).await?;
        reference_images.push(image);
    }
    let mut generated = images::generate(
        store,
        &pending.conversation_id,
        description,
        aspect_ratio,
        &reference_images,
    )
    .await?;
    let save_folder = pending.image_save_folder.clone().unwrap_or_else(|| {
        std::env::temp_dir()
            .join("modelbridge-images")
            .to_string_lossy()
            .into_owned()
    });
    let target_path =
        images::build_output_path(&save_folder, filename, &generated.mime_type, now_ms());
    let saved_path = write_generated_image(
        runtime,
        transport,
        &pending.call,
        &target_path,
        generated.bytes.clone(),
    )
    .await?;
    generated.file_path = saved_path;
    Ok(generated)
}

async fn read_reference_image(
    runtime: &CursorToolRuntime,
    transport: &TransportHandle,
    call: &ToolCall,
    path: &str,
    index: usize,
) -> Result<ReferenceImage> {
    let response = execute_internal_exec(runtime, transport, |id| {
        interaction::image_read_request(id, call, path.to_owned())
    })
    .await?;
    let read_result = match response {
        pb::exec_client_message::Message::ReadResult(result)
        | pb::exec_client_message::Message::RedactedReadResult(result) => result,
        _ => {
            return Err(Error::Protocol(format!(
                "Could not read {path}: unexpected Cursor Read response. No image was generated."
            )));
        }
    };
    use pb::{read_result::Result as ReadRes, read_success::Output};
    match read_result.result {
        Some(ReadRes::Success(success)) => match success.output {
            Some(Output::Data(bytes)) => images::validate_reference_image(bytes, path, index),
            _ => Err(Error::Protocol(format!(
                "Not an image: {path}. No image was generated."
            ))),
        },
        Some(ReadRes::FileNotFound(_)) => Err(Error::Protocol(format!(
            "Could not find {path}. No image was generated."
        ))),
        Some(ReadRes::PermissionDenied(_)) => Err(Error::Protocol(format!(
            "Could not read {path}: permission denied. No image was generated."
        ))),
        Some(ReadRes::InvalidFile(invalid)) => Err(Error::Protocol(format!(
            "Could not read {path}: {}. No image was generated.",
            invalid.reason
        ))),
        Some(ReadRes::Rejected(rejected)) => Err(Error::Protocol(format!(
            "Could not read {path}: {}. No image was generated.",
            rejected.reason
        ))),
        Some(ReadRes::Error(error)) => Err(Error::Protocol(format!(
            "Could not read {path}: {}. No image was generated.",
            error.error
        ))),
        None => Err(Error::Protocol(format!(
            "Could not read {path}: empty read result. No image was generated."
        ))),
    }
}

async fn write_generated_image(
    runtime: &CursorToolRuntime,
    transport: &TransportHandle,
    call: &ToolCall,
    target_path: &str,
    bytes: Vec<u8>,
) -> Result<String> {
    let response = execute_internal_exec(runtime, transport, |id| {
        interaction::image_write_request(id, call, target_path.to_owned(), bytes)
    })
    .await?;
    let write_result = match response {
        pb::exec_client_message::Message::WriteResult(result) => result,
        _ => {
            return Err(Error::Protocol(
                "Failed to save generated image: unexpected Cursor Write response".into(),
            ));
        }
    };
    use pb::write_result::Result as WriteRes;
    match write_result.result {
        Some(WriteRes::Success(success)) => {
            Ok(images::resolve_saved_path(target_path, &success.path))
        }
        Some(WriteRes::PermissionDenied(denied)) => Err(Error::Protocol(format!(
            "Failed to save generated image: permission denied ({})",
            denied.error
        ))),
        Some(WriteRes::NoSpace(_)) => Err(Error::Protocol(
            "Failed to save generated image: No space left on device".into(),
        )),
        Some(WriteRes::Rejected(rejected)) => Err(Error::Protocol(format!(
            "Failed to save generated image: rejected ({})",
            rejected.reason
        ))),
        Some(WriteRes::Error(error)) => Err(Error::Protocol(format!(
            "Failed to save generated image: {}",
            error.error
        ))),
        None => Err(Error::Protocol(
            "Failed to save generated image: empty write result".into(),
        )),
    }
}

async fn execute_internal_exec(
    runtime: &CursorToolRuntime,
    transport: &TransportHandle,
    build_message: impl FnOnce(u32) -> pb::AgentServerMessage,
) -> Result<pb::exec_client_message::Message> {
    let (id, receiver) = runtime.reserve_internal_exec().await?;
    let message = build_message(id);
    if let Err(error) = transport.emit(&message) {
        runtime.discard_internal_exec(id).await;
        return Err(error);
    }
    let disconnect = transport.disconnect_token();
    let result = tokio::select! {
        biased;
        _ = disconnect.cancelled() => Err(Error::Cancelled),
        result = receiver => result.map_err(|_| Error::Cancelled)?,
        _ = tokio::time::sleep(IMAGE_EXEC_TIMEOUT) => Err(Error::Protocol("Cursor image file operation timed out".into())),
    };
    if result.is_err() {
        runtime.discard_internal_exec(id).await;
    }
    result
}

fn start_web_search(
    results: ToolResultSender,
    search: WebSearch,
    pending: PendingInteraction,
) -> Result<()> {
    // Claude Code 习惯的 query 作为 search_term 的别名兼容。
    let query = ["search_term", "query"]
        .iter()
        .find_map(|name| {
            pending
                .call
                .arguments
                .get(name)
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.trim().is_empty())
        })
        .ok_or_else(|| Error::Protocol("WebSearch is missing search_term".into()))?
        .to_string();
    tokio::spawn(async move {
        let outcome = search
            .search(&query)
            .await
            .map_err(|error| error.to_string());
        match result::complete_web_search(pending, outcome) {
            Ok(completion) => results.send(completion),
            Err(error) => results.send_error(error),
        }
    });
    Ok(())
}
