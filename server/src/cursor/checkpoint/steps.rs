//! Buffers Conversation steps that have not yet been persisted.
use std::time::Duration;

use uuid::Uuid;

use crate::cursor::{
    protocol::proto::agent::v1 as pb,
    tools::{runtime::now_ms, tool_call_result::ToolCompletion},
};

#[derive(Default)]
pub struct PendingSteps {
    pub steps: Vec<pb::ConversationStep>,
    pub read_paths: Vec<String>,
}

#[derive(Default)]
pub struct StepBuffer {
    steps: Vec<pb::ConversationStep>,
    read_paths: Vec<String>,
    text: pb::AssistantMessage,
    thinking: pb::ThinkingMessage,
}

impl StepBuffer {
    pub fn text_delta(&mut self, delta: &str) -> &str {
        self.text.started_at_ms.get_or_insert_with(now_ms);
        self.text.text.push_str(delta);
        self.text
            .message_id
            .get_or_insert_with(|| Uuid::new_v4().to_string())
    }

    pub fn finish_text(&mut self) {
        let mut message = std::mem::take(&mut self.text);
        if message.text.is_empty() {
            return;
        }
        message.completed_at_ms = Some(now_ms());
        self.steps.push(pb::ConversationStep {
            message: Some(pb::conversation_step::Message::AssistantMessage(message)),
        });
    }

    pub fn thinking_delta(&mut self, delta: &str) {
        self.thinking.started_at_ms.get_or_insert_with(now_ms);
        self.thinking.text.push_str(delta);
    }

    pub fn finish_thinking(&mut self, duration: Duration) {
        let mut message = std::mem::take(&mut self.thinking);
        if message.text.is_empty() {
            return;
        }
        message.duration_ms = duration.as_millis().min(u32::MAX as u128) as u32;
        message.completed_at_ms = Some(now_ms());
        self.steps.push(pb::ConversationStep {
            message: Some(pb::conversation_step::Message::ThinkingMessage(message)),
        });
    }

    pub fn tool_completed(&mut self, completion: &ToolCompletion) {
        if let Some(pb::tool_call::Tool::ReadToolCall(read)) = &completion.tool_call().tool {
            if matches!(
                read.result
                    .as_ref()
                    .and_then(|result| result.result.as_ref()),
                Some(pb::read_tool_result::Result::Success(_))
            ) {
                if let Some(path) = read.args.as_ref().map(|args| &args.path) {
                    if !path.is_empty() && !self.read_paths.contains(path) {
                        self.read_paths.push(path.clone());
                    }
                }
            }
        }
        self.steps.push(pb::ConversationStep {
            message: Some(pb::conversation_step::Message::ToolCall(
                completion.tool_call().clone(),
            )),
        });
    }

    pub fn finish_model_attempt(&mut self) {
        self.finish_text();
        self.finish_thinking(Duration::ZERO);
    }

    pub fn discard_model_output(&mut self) {
        self.text = Default::default();
        self.thinking = Default::default();
        self.steps.retain(|step| {
            !matches!(
                step.message,
                Some(
                    pb::conversation_step::Message::AssistantMessage(_)
                        | pb::conversation_step::Message::ThinkingMessage(_)
                )
            )
        });
    }

    pub fn take(&mut self) -> PendingSteps {
        PendingSteps {
            steps: std::mem::take(&mut self.steps),
            read_paths: std::mem::take(&mut self.read_paths),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streamed_text_and_checkpoint_share_one_id_per_segment() {
        let mut buffer = StepBuffer::default();
        let id = buffer.text_delta("first").to_owned();
        assert_eq!(buffer.text_delta(" part"), id);
        let update = crate::cursor::protocol::events::text_delta(" part".into(), &id);
        let Some(pb::agent_server_message::Message::InteractionUpdate(update)) = update.message
        else {
            panic!("expected text update");
        };
        assert!(
            matches!(update.message, Some(pb::interaction_update::Message::TextDelta(delta))
            if delta.message_id.as_deref() == Some(id.as_str()))
        );
        buffer.finish_text();
        let steps = buffer.take().steps;
        assert!(
            matches!(&steps[0].message, Some(pb::conversation_step::Message::AssistantMessage(message))
            if message.message_id.as_deref() == Some(id.as_str()) && message.text == "first part"
                && message.started_at_ms.is_some() && message.completed_at_ms.is_some())
        );
        let next = buffer.text_delta("second").to_owned();
        assert_ne!(next, id);
        buffer.discard_model_output();
        assert_ne!(buffer.text_delta("retry"), next);
    }

    #[test]
    fn failed_attempt_output_is_retained_for_the_next_checkpoint() {
        let mut buffer = StepBuffer::default();
        let _ = buffer.text_delta("partial answer");
        buffer.thinking_delta("partial reasoning");

        buffer.finish_model_attempt();

        let steps = buffer.take().steps;
        assert_eq!(steps.len(), 2);
        assert!(matches!(
            &steps[0].message,
            Some(pb::conversation_step::Message::AssistantMessage(message))
                if message.text == "partial answer"
        ));
        assert!(matches!(
            &steps[1].message,
            Some(pb::conversation_step::Message::ThinkingMessage(message))
                if message.text == "partial reasoning"
        ));
    }

    #[test]
    fn interrupted_model_output_is_not_persisted_as_checkpoint_steps() {
        let mut buffer = StepBuffer::default();
        let _ = buffer.text_delta("partial answer");
        buffer.finish_text();
        buffer.thinking_delta("partial reasoning");
        buffer.finish_thinking(Duration::from_millis(25));

        buffer.discard_model_output();

        assert!(buffer.take().steps.is_empty());
    }
}
