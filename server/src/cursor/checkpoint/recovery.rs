//! Restores Conversation Messages and pending Tool state from a checkpoint.
use crate::{
    cursor::{
        checkpoint::messages,
        protocol::{
            image::sniff_image_mime, inference::MAX_DECOMPRESSED_REQUEST_BYTES,
            proto::agent::v1 as pb,
        },
    },
    model::{CanonicalMessage, ContentPart, ConversationId, MessageContent},
    store::BlobId,
    Error, Result,
};

use super::{attachments::Attachments, CheckpointBuilder};

fn previous_image<'a>(
    message: &'a CanonicalMessage,
    index: usize,
    source: &messages::ImageSource,
) -> Option<&'a [u8]> {
    let parts = match &message.content {
        MessageContent::Parts { parts } => parts,
        MessageContent::ToolResult(tool) => &tool.provider_parts,
        _ => return None,
    };
    let ContentPart::Image { data, .. } = parts.get(index)? else {
        return None;
    };
    match source {
        messages::ImageSource::Digest(id) if &BlobId::digest(data) == id => Some(data),
        messages::ImageSource::Attachment(_) if message.message_id.starts_with("cursor-root:") => {
            Some(data)
        }
        _ => None,
    }
}

impl CheckpointBuilder {
    pub async fn import_prefetched(&self, blobs: &[pb::PreFetchedBlob]) -> Result<()> {
        for blob in blobs {
            let expected = BlobId::from_bytes(&blob.id)?;
            self.sync.cache_received(&expected, &blob.value).await?;
        }
        Ok(())
    }

    pub async fn hydrate_messages(
        &self,
        state: Option<&pb::ConversationStateStructure>,
        prefetched: &[pb::PreFetchedBlob],
        conversation_id: &ConversationId,
    ) -> Result<Vec<CanonicalMessage>> {
        self.recover_history(state, prefetched, conversation_id, None)
            .await
    }

    pub(crate) async fn hydrate_with_history(
        &mut self,
        state: Option<&pb::ConversationStateStructure>,
        prefetched: &[pb::PreFetchedBlob],
        conversation_id: &ConversationId,
        history: Option<&pb::ConversationHistory>,
    ) -> Result<Vec<CanonicalMessage>> {
        let messages = self
            .recover_history(state, prefetched, conversation_id, history)
            .await?;
        if messages.len() > self.base.root_prompt_messages_json.len() {
            self.ensure_roots()?.base_count = messages.len();
        }
        Ok(messages)
    }

    async fn recover_history(
        &self,
        state: Option<&pb::ConversationStateStructure>,
        prefetched: &[pb::PreFetchedBlob],
        conversation_id: &ConversationId,
        history: Option<&pb::ConversationHistory>,
    ) -> Result<Vec<CanonicalMessage>> {
        let mut messages = Vec::new();
        let Some(state) = state else {
            return Ok(messages);
        };
        let mut images = None;
        let mut remaining_bytes = MAX_DECOMPRESSED_REQUEST_BYTES;
        let mut invalid_inline = 0;
        let mut unavailable_references = 0;
        let mut restored_references = 0;
        for (ordinal, raw_id) in state.root_prompt_messages_json.iter().enumerate() {
            let id = BlobId::from_bytes(raw_id)?;
            let Some(data) = self.sync.get(&id).await? else {
                return Err(Error::Protocol("missing message Blob".into()));
            };
            let root_id = format!("cursor-root:{}:{ordinal}", id.to_base64());
            for (mut message, pending) in messages::decode_with_images(&data, root_id)? {
                let content_parts = match &message.content {
                    MessageContent::ToolResult(tool) => {
                        if !tool.provider_parts.is_empty() {
                            message.message_id.push_str(":media");
                        }
                        tool.provider_parts.as_slice()
                    }
                    MessageContent::Parts { parts } => parts.as_slice(),
                    MessageContent::Assistant { .. } => &[],
                };
                if message.message_id.starts_with("cursor-root:") && content_parts.iter().any(|part| {
                    matches!(part, ContentPart::File { .. }) || matches!(part, ContentPart::Text { text } if text == "[Historical file unavailable]")
                }) {
                    message.message_id.push_str(":files");
                }
                invalid_inline += pending.invalid_inline;
                unavailable_references += pending.invalid_references;
                if pending.references.is_empty()
                    && pending.invalid_references + pending.invalid_inline == 0
                {
                    messages.push(message);
                    continue;
                }
                if message.message_id.starts_with("cursor-root:") {
                    message.message_id.push_str(":images");
                }
                let mut variant = pending.references.is_empty();
                if !pending.references.is_empty() {
                    let previous = self
                        .store
                        .message(conversation_id, &message.message_id)
                        .await?;
                    let parts = match &mut message.content {
                        MessageContent::Parts { parts } => parts,
                        MessageContent::ToolResult(tool) => &mut tool.provider_parts,
                        _ => {
                            return Err(Error::Protocol(
                                "Cursor image reference outside message parts".into(),
                            ))
                        }
                    };
                    let images = images
                        .get_or_insert_with(|| Attachments::collect(state, prefetched, history));
                    let mut restored = false;
                    for reference in pending.references {
                        let image = images
                            .get(&reference.source)
                            .or_else(|| {
                                if !images.permits_previous(&reference.source) {
                                    return None;
                                }
                                previous_image(
                                    previous.as_ref()?,
                                    reference.index,
                                    &reference.source,
                                )
                            })
                            .and_then(|data| Some((sniff_image_mime(data)?, data)));
                        let Some((mime, data)) = image.filter(|(_, data)| {
                            data.len() <= remaining_bytes
                                && reference.size_bytes.is_none_or(|size| size == data.len())
                        }) else {
                            unavailable_references += 1;
                            continue;
                        };
                        restored = true;
                        remaining_bytes -= data.len();
                        let target = parts.get_mut(reference.index).ok_or_else(|| {
                            Error::Protocol("invalid checkpoint image position".into())
                        })?;
                        *target = ContentPart::Image {
                            mime_type: mime.into(),
                            data: data.to_vec(),
                        };
                        restored_references += 1;
                    }
                    variant =
                        !restored || previous.as_ref().is_some_and(|stored| stored != &message);
                }
                if variant && message.message_id.starts_with("cursor-root:") {
                    let digest = BlobId::digest(&serde_json::to_vec(&message.content)?);
                    message
                        .message_id
                        .push_str(&format!(":{}", digest.to_base64()));
                }
                messages.push(message);
            }
        }
        if invalid_inline + unavailable_references + restored_references > 0 {
            tracing::info!(
                invalid_inline,
                unavailable_references,
                restored_references,
                "Cursor diagnostic: checkpoint image recovery"
            );
        }
        Ok(messages)
    }
}
