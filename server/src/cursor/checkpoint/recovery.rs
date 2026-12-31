//! Restores Conversation Messages and pending Tool state from a checkpoint.
use std::collections::HashMap;

use crate::{
    cursor::{
        checkpoint::messages,
        protocol::{inference::MAX_DECOMPRESSED_REQUEST_BYTES, proto::agent::v1 as pb},
    },
    model::{CanonicalMessage, ContentPart, ConversationId, MessageContent},
    store::BlobId,
    Error, Result,
};

use super::CheckpointBuilder;

impl CheckpointBuilder {
    pub async fn import_prefetched(&self, blobs: &[pb::PreFetchedBlob]) -> Result<()> {
        for blob in blobs {
            let expected = BlobId::from_bytes(&blob.id)?;
            let actual = self.store.put_blob(&blob.value, &[]).await?;
            if expected != actual {
                return Err(Error::Protocol("prefetched Blob hash mismatch".into()));
            }
        }
        Ok(())
    }

    pub async fn hydrate_messages(
        &self,
        state: Option<&pb::ConversationStateStructure>,
        prefetched: &[pb::PreFetchedBlob],
        conversation_id: &ConversationId,
    ) -> Result<Vec<CanonicalMessage>> {
        let mut messages = Vec::new();
        let Some(state) = state else {
            return Ok(messages);
        };
        let images = prefetched
            .iter()
            .filter_map(|blob| {
                let mime = messages::sniff_image_mime(&blob.value)?;
                let id = BlobId::from_bytes(&blob.id).ok()?;
                (BlobId::digest(&blob.value) == id).then_some((id, (mime, blob.value.as_slice())))
            })
            .collect::<HashMap<_, _>>();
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
            let (mut message, pending) = messages::decode_with_images(&data, root_id)?;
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
            if !pending.references.is_empty() {
                let previous = self
                    .store
                    .message(conversation_id, &message.message_id)
                    .await?;
                let MessageContent::Parts { parts } = &mut message.content else {
                    return Err(Error::Protocol(
                        "Cursor image reference outside message parts".into(),
                    ));
                };
                let mut restored_indices = Vec::new();
                for reference in pending.references {
                    let image = images.get(&reference.id).copied().or_else(|| {
                        let MessageContent::Parts { parts } = &previous.as_ref()?.content else {
                            return None;
                        };
                        let ContentPart::Image { data, .. } = parts.get(reference.index)? else {
                            return None;
                        };
                        let mime = messages::sniff_image_mime(data)?;
                        (BlobId::digest(data) == reference.id).then_some((mime, data.as_slice()))
                    });
                    let Some((mime, data)) = image.filter(|(_, data)| {
                        data.len() <= remaining_bytes
                            && reference.size_bytes.is_none_or(|size| size == data.len())
                    }) else {
                        unavailable_references += 1;
                        continue;
                    };
                    restored_indices.extend_from_slice(&(reference.index as u64).to_le_bytes());
                    remaining_bytes -= data.len();
                    parts[reference.index] = ContentPart::Image {
                        mime_type: mime.into(),
                        data: data.to_vec(),
                    };
                    restored_references += 1;
                }
                if message.message_id.starts_with("cursor-root:")
                    && (restored_indices.is_empty()
                        || previous.as_ref().is_some_and(|stored| stored != &message))
                {
                    message.message_id.push_str(&format!(
                        ":{}",
                        BlobId::digest(&restored_indices).to_base64()
                    ));
                }
            }
            messages.push(message);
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
