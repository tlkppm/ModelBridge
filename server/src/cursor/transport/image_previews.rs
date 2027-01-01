use std::sync::Arc;

use futures_util::StreamExt;
use tokio_util::sync::CancellationToken;

use crate::{
    model::{ContentPart, ModelInvocation, ProjectedContent, ProjectedMessage, ToolResultContent},
    provider::{FinishReason, ModelEvent, Provider, ProviderStream},
};

pub(super) struct ImagePreviewProvider(pub(super) Arc<dyn Provider>);

impl Provider for ImagePreviewProvider {
    fn stream(
        &self,
        mut invocation: ModelInvocation,
        cancellation: CancellationToken,
    ) -> ProviderStream {
        let request = &mut invocation.request;
        let send_message = request
            .prompt
            .tools
            .iter()
            .any(|tool| tool.name == "SendMessage");
        let display_tool = if send_message { "SendMessage" } else { "Read" };
        let mut can_generate = false;
        for tool in &mut request.prompt.tools {
            if is_generate_image(&tool.name) {
                can_generate = true;
                if send_message {
                    tool.description = tool.description.replace(
                        "Do not repeat generated images as Markdown in your response; the client displays tool-generated images automatically.",
                        "Show the saved image in the user-visible SendMessage reply using the preview returned by the tool.",
                    );
                }
            }
            if tool.name == display_tool {
                tool.description.push_str(
                    "\nWhen asked to show an existing local image, use Markdown image syntax with its verified absolute path, forward slashes and angle brackets. Never regenerate it or paste base64 for a preview.",
                );
                if !tool.description.contains("<video") {
                    tool.description.push_str(
                        "\nDo not use Read for a video. Show a requested local video with <video src=\"PATH\" controls></video>. Use forward slashes. On Windows use a bare drive such as D:/目录/文件.mp4 and never prefix it with a slash. On macOS and Linux keep the leading slash.",
                    );
                }
            }
        }
        if !can_generate {
            return self.0.stream(invocation, cancellation);
        }
        let paths = pending_images(&mut request.history, send_message);
        let stream = self.0.stream(invocation, cancellation);
        if paths.is_empty() {
            return stream;
        }
        with_previews(stream, paths)
    }
}

fn is_generate_image(name: &str) -> bool {
    matches!(name, "GenerateImage" | "generate_image")
}

fn saved_path(result: &ToolResultContent) -> Option<String> {
    if result.is_error || !is_generate_image(&result.name) {
        return None;
    }
    if let Some(image) = &result.image {
        if let Some(path) = preview_path(&image.path) {
            return Some(path);
        }
    }
    saved_result_path(&result.content).or_else(|| {
        result.provider_parts.iter().find_map(|part| match part {
            ContentPart::Text { text } => saved_result_path(text),
            ContentPart::Image { .. } | ContentPart::File { .. } => None,
        })
    })
}

fn saved_result_path(text: &str) -> Option<String> {
    let text = text.trim();
    if text.starts_with('{') {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let result = value.get("result").unwrap_or(&value);
        if [&value, result].into_iter().any(|item| {
            item.get("error").is_some_and(|error| !error.is_null())
                || item.get("isError").and_then(|flag| flag.as_bool()) == Some(true)
        }) {
            return None;
        }
        let success = match result.get("case").and_then(|case| case.as_str()) {
            Some("success") => result.get("value")?,
            Some(_) => return None,
            None => result.get("success").unwrap_or(result),
        };
        return preview_path(
            success
                .get("filePath")
                .or_else(|| success.get("file_path"))?
                .as_str()?,
        );
    }
    let mut lines = text.lines();
    let first = lines.next()?;
    let path = first
        .strip_prefix("Successfully generated image at: ")
        .or_else(|| {
            if !first.starts_with("Successfully generated image.") {
                return None;
            }
            lines
                .next()?
                .strip_prefix("<img src=\"")?
                .split_once('"')
                .map(|(src, _)| src)
        })?;
    preview_path(path)
}

fn preview_path(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    let rooted = path.starts_with('/')
        || (path.as_bytes().first()?.is_ascii_alphabetic() && path.get(1..3) == Some(":/"));
    if !rooted
        || path.starts_with("//")
        || path.contains(['<', '>', '"', '?', '#'])
        || path.chars().any(char::is_control)
        || path.split('/').any(|part| part == "..")
    {
        return None;
    }
    let (folder, filename) = path.rsplit_once('/')?;
    let extension = filename.rsplit_once('.')?.1.to_ascii_lowercase();
    if !folder.ends_with("/assets")
        || !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif")
    {
        return None;
    }
    let mut depth = 0;
    for ch in path.chars() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => return None,
            ')' => depth -= 1,
            _ => {}
        }
    }
    (depth == 0).then_some(path)
}

fn pending_images(history: &mut [ProjectedMessage], send_message: bool) -> Vec<String> {
    let start = history
        .iter()
        .rposition(|message| match &message.content {
            ProjectedContent::Parts(_) => true,
            ProjectedContent::Assistant { calls, .. } => calls.is_empty(),
            ProjectedContent::ToolResult(_) => false,
        })
        .map_or(0, |index| index + 1);
    let mut images = Vec::<(usize, String)>::new();
    for (index, message) in history.iter().enumerate().skip(start) {
        match &message.content {
            ProjectedContent::ToolResult(result) => {
                if let Some(path) = saved_path(result) {
                    if !images.iter().any(|(_, existing)| existing == &path) {
                        images.push((index, path));
                    }
                }
            }
            ProjectedContent::Assistant { text, calls, .. } if !images.is_empty() => {
                images.retain(|(_, path)| !includes_image(text, path));
                for call in calls.iter().filter(|call| call.name == "SendMessage") {
                    let message = &call.arguments;
                    for text in [
                        "/message",
                        "/text/content",
                        "/message/text/content",
                        "/message/value/content",
                    ]
                    .into_iter()
                    .filter_map(|path| message.pointer(path)?.as_str())
                    {
                        images.retain(|(_, path)| !includes_image(text, path));
                    }
                    for field in [
                        "/attachment/url",
                        "/message/attachment/url",
                        "/message/value/url",
                    ] {
                        if let Some(url) = message.pointer(field).and_then(|url| url.as_str()) {
                            images.retain(|(_, path)| !same_target(url, path));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if send_message {
        for (index, path) in &images {
            if let ProjectedContent::ToolResult(result) = &mut history[*index].content {
                add_message_guidance(result, path);
            }
        }
    }
    images.into_iter().map(|(_, path)| path).collect()
}

fn same_target(url: &str, path: &str) -> bool {
    let normalized = url.trim().replace('\\', "/").replace("%20", " ");
    normalized == path
        || normalized.strip_prefix("file:///") == Some(path.strip_prefix('/').unwrap_or(path))
}

fn includes_image(text: &str, path: &str) -> bool {
    let normalized = text.replace('\\', "/").replace("%20", " ");
    normalized
        .split("![")
        .skip(1)
        .filter_map(|image| image.split_once("]("))
        .any(|(_, target)| {
            target
                .trim_start()
                .trim_start_matches('<')
                .strip_prefix(path)
                .is_some_and(|rest| rest.starts_with(['>', ')', ' ']))
        })
        || normalized.contains(&format!("src=\"{path}\""))
}

fn preview(path: &str) -> String {
    format!("![Generated image](<{path}>)")
}

fn add_message_guidance(result: &mut ToolResultContent, path: &str) {
    let guidance = format!(
        "Include this preview in the user-visible SendMessage reply.\n{}",
        preview(path)
    );
    let update = |text: &mut String| {
        const OLD: &str = "Do not repeat this image as a Markdown reference; it is already displayed to the user.";
        if text.contains(OLD) {
            *text = text.replace(OLD, &guidance);
        } else {
            text.push('\n');
            text.push_str(&guidance);
        }
    };
    for part in &mut result.provider_parts {
        if let ContentPart::Text { text } = part {
            if text == &result.content {
                update(text);
            }
        }
    }
    update(&mut result.content);
}

fn with_previews(mut stream: ProviderStream, paths: Vec<String>) -> ProviderStream {
    Box::pin(async_stream::try_stream! {
        let mut text = String::new();
        let mut called_tool = false;
        while let Some(event) = stream.next().await {
            let event = event?;
            match &event {
                ModelEvent::TextDelta(delta) => text.push_str(delta),
                ModelEvent::ToolCallStart { .. } => called_tool = true,
                ModelEvent::Done(FinishReason::Stop) if !called_tool => {
                    let images = paths.iter().filter(|path| !includes_image(&text, path))
                        .map(|path| preview(path)).collect::<Vec<_>>();
                    if !images.is_empty() {
                        let separator = if text.is_empty() { "" } else { "\n\n" };
                        yield ModelEvent::TextStart;
                        yield ModelEvent::TextDelta(format!("{separator}{}", images.join("\n\n")));
                        yield ModelEvent::TextEnd;
                    }
                }
                _ => {}
            }
            yield event;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cursor::{
            inference::{response::stream_provider_invocation, ReplayStateCache},
            protocol::inference::{
                inference_stream_response::Response, run_inference_server_message::Message,
            },
        },
        model::Role,
    };
    use futures_util::{stream, TryStreamExt};

    fn generated(path: &str) -> ProjectedMessage {
        let content = format!("Successfully generated image at: {path}\nAlways use this absolute path when referring to the image. Do not repeat this image as a Markdown reference; it is already displayed to the user.");
        ProjectedMessage {
            message_id: "image".into(),
            role: Role::Tool,
            content: ProjectedContent::ToolResult(ToolResultContent {
                call_id: "generate".into(),
                name: "GenerateImage".into(),
                provider_parts: vec![ContentPart::Text {
                    text: content.clone(),
                }],
                content,
                is_error: false,
                image: None,
            }),
        }
    }

    #[test]
    fn previews_only_current_successful_local_images() {
        let mut failed = generated("/app/assets/failed.jpg");
        if let ProjectedContent::ToolResult(result) = &mut failed.content {
            result.is_error = true;
        }
        let mut history = vec![
            generated("/app/assets/old.png"),
            ProjectedMessage {
                message_id: "new".into(),
                role: Role::User,
                content: ProjectedContent::Parts(Vec::new()),
            },
            failed,
            generated("https://example.invalid/assets/external.png"),
            generated(r"\\share\assets\external.png"),
            generated("/app/assets/../assets/invalid.png"),
            generated("/app/assets/x)![other](evil.png"),
            generated("/app/assets/file.txt"),
            generated(r"C:\my project\assets\图 (1).png"),
            generated("C:/my project/assets/图 (1).png"),
            generated("/app/assets/photo.webp"),
        ];
        assert_eq!(
            pending_images(&mut history, false),
            ["C:/my project/assets/图 (1).png", "/app/assets/photo.webp"]
        );
    }

    #[test]
    fn artifact_image_is_not_repeated_after_a_send_message_call() {
        let mut artifact = generated("/work/assets/test.png");
        if let ProjectedContent::ToolResult(result) = &mut artifact.content {
            result.content = "Successfully generated image. Display it in your response using:\n<img src=\"/work/assets/test.png\" alt=\"Generated image\" />".into();
            assert_eq!(saved_path(result).as_deref(), Some("/work/assets/test.png"));
        }
        let sent = ProjectedMessage {
            message_id: "sent".into(),
            role: Role::Assistant,
            content: ProjectedContent::Assistant {
                text: String::new(),
                thinking: String::new(),
                replay_state: None,
                calls: vec![crate::model::ToolCallContent {
                    index: 0,
                    name: "SendMessage".into(),
                    call_id: "show".into(),
                    arguments: serde_json::json!({"message": "![example](</work/assets/test.png>)"}),
                }],
            },
        };
        assert!(pending_images(&mut [artifact, sent], true).is_empty());
    }

    #[test]
    fn structured_image_results_require_success_and_a_safe_destination() {
        for value in [
            serde_json::json!({"result":{"case":"success","value":{"filePath":"/work/assets/a.png"}}}),
            serde_json::json!({"success":{"file_path":"/work/assets/a.png"}}),
        ] {
            assert_eq!(
                saved_result_path(&value.to_string()).as_deref(),
                Some("/work/assets/a.png")
            );
        }
        for value in [
            serde_json::json!({"result":{"case":"error","value":{"filePath":"/work/assets/a.png"}}}),
            serde_json::json!({"error":"failed", "result":{"filePath":"/work/assets/a.png"}}),
            serde_json::json!({"filePath":"https://example.invalid/assets/a.png"}),
        ] {
            assert_eq!(saved_result_path(&value.to_string()), None);
        }
        assert_eq!(
            saved_result_path("failed\n<img src=\"/work/assets/a.png\">"),
            None
        );
    }

    #[test]
    fn native_send_message_only_removes_the_matching_preview() {
        for arguments in [
            serde_json::json!({"message":{"case":"text","value":{"content":"![image](</work/assets/a 1.png>)"}}}),
            serde_json::json!({"attachment":{"url":"file:///work/assets/a%201.png"}}),
        ] {
            let sent = ProjectedMessage {
                message_id: "sent".into(),
                role: Role::Assistant,
                content: ProjectedContent::Assistant {
                    text: String::new(),
                    thinking: String::new(),
                    replay_state: None,
                    calls: vec![crate::model::ToolCallContent {
                        index: 0,
                        name: "SendMessage".into(),
                        call_id: "show".into(),
                        arguments,
                    }],
                },
            };
            let mut history = [
                generated("/work/assets/a 1.png"),
                generated("/work/assets/b.png"),
                sent,
            ];
            assert_eq!(pending_images(&mut history, true), ["/work/assets/b.png"]);
        }
    }

    #[test]
    fn sent_message_guidance_preserves_image_parts_and_drops_conflicting_instruction() {
        let mut history = [generated("/app/assets/photo.jpg")];
        let image = ContentPart::Image {
            mime_type: "image/jpeg".into(),
            data: vec![1, 2, 3],
        };
        if let ProjectedContent::ToolResult(result) = &mut history[0].content {
            result.provider_parts.push(image.clone());
        }
        pending_images(&mut history, true);
        let ProjectedContent::ToolResult(result) = &history[0].content else {
            panic!("missing tool result")
        };
        assert!(result.content.contains("SendMessage"));
        assert!(result
            .content
            .contains("![Generated image](</app/assets/photo.jpg>)"));
        assert!(!result.content.contains("Do not repeat"));
        assert_eq!(
            result.provider_parts,
            [
                ContentPart::Text {
                    text: result.content.clone()
                },
                image
            ]
        );
    }

    #[tokio::test]
    async fn inference_stream_and_saved_response_show_each_image_once() {
        let mut history = [
            generated("/app/assets/a.png"),
            generated(r"C:\my project\assets\b.jpg"),
        ];
        let events = vec![
            ModelEvent::TextStart,
            ModelEvent::TextDelta("![first](/app/".into()),
            ModelEvent::TextDelta("assets/a.png)".into()),
            ModelEvent::TextEnd,
            ModelEvent::Done(FinishReason::Stop),
        ];
        let stream = with_previews(
            Box::pin(stream::iter(events.into_iter().map(Ok))),
            pending_images(&mut history, false),
        );
        let mut live = String::new();
        let mut saved = None;
        stream_provider_invocation(
            "preview".into(),
            "test".into(),
            4096,
            stream,
            Arc::new(ReplayStateCache::default()),
            |payload| {
                if let Message::InvocationResponse(response) = payload {
                    match response.response.and_then(|part| part.response) {
                        Some(Response::TextPart(part)) => live.push_str(&part.text),
                        Some(Response::ResponseInfo(info)) => {
                            saved = info.messages.into_iter().next()
                        }
                        _ => {}
                    }
                }
                true
            },
            CancellationToken::new(),
        )
        .await;
        assert_eq!(
            live,
            "![first](/app/assets/a.png)\n\n![Generated image](<C:/my project/assets/b.jpg>)"
        );
        let saved = saved.unwrap();
        assert_eq!(saved.content.as_deref(), Some(live.as_str()));
        assert_eq!(saved.assistant_text_parts.concat(), live);
    }

    #[tokio::test]
    async fn unfinished_turns_do_not_add_previews() {
        for reason in [FinishReason::Length, FinishReason::ToolUse] {
            let events = vec![ModelEvent::Done(reason)];
            let stream = Box::pin(stream::iter(events.clone().into_iter().map(Ok)));
            let output = with_previews(stream, vec!["/app/assets/a.png".into()])
                .try_collect::<Vec<_>>()
                .await
                .unwrap();
            assert_eq!(output, events);
        }
    }
}
