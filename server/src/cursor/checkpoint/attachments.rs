use std::{borrow::Cow, collections::HashMap};

use prost::Message;

use crate::{
    cursor::protocol::{
        image::{decode_base64_or_data_url, selections, sniff_image_mime, Source},
        inference::MAX_DECOMPRESSED_REQUEST_BYTES,
        proto::agent::v1 as pb,
    },
    store::BlobId,
};

use super::messages::ImageSource;

#[derive(Default)]
pub(super) struct Attachments<'a> {
    data: HashMap<BlobId, Cow<'a, [u8]>>,
    paths: HashMap<String, Option<BlobId>>,
}

impl<'a> Attachments<'a> {
    pub(super) fn collect(
        state: &pb::ConversationStateStructure,
        prefetched: &'a [pb::PreFetchedBlob],
        history: Option<&pb::ConversationHistory>,
    ) -> Self {
        use pb::conversation_history_message::Message as Entry;
        let mut sources = Self::default();
        let mut blobs = HashMap::new();
        for blob in prefetched {
            let Ok(id) = BlobId::from_bytes(&blob.id) else {
                continue;
            };
            if BlobId::digest(&blob.value) != id {
                continue;
            }
            if sniff_image_mime(&blob.value).is_some() {
                sources.data.insert(id, Cow::Borrowed(&blob.value));
            } else {
                blobs.insert(blob.id.as_slice(), blob.value.as_slice());
            }
        }
        let mut budget = MAX_DECOMPRESSED_REQUEST_BYTES;
        for message in history.into_iter().flat_map(|history| &history.messages) {
            match &message.message {
                Some(Entry::User(user)) => {
                    for part in &user.content {
                        if let Some(pb::conversation_history_user_content::Content::Image(image)) =
                            &part.content
                        {
                            sources.add_history(image, &mut budget);
                        }
                    }
                }
                Some(Entry::Tool(tool)) if !tool.is_error.unwrap_or_default() => {
                    for part in &tool.content {
                        if let Some(pb::conversation_history_tool_result_content::Content::Image(
                            image,
                        )) = &part.content
                        {
                            sources.add_history(image, &mut budget);
                        }
                    }
                }
                _ => {}
            }
        }
        for turn_id in &state.turns {
            let Some(bytes) = blobs.remove(turn_id.as_slice()) else {
                continue;
            };
            let Ok(turn) = pb::ConversationTurnStructure::decode(bytes) else {
                continue;
            };
            let Some(pb::conversation_turn_structure::Turn::AgentConversationTurn(turn)) =
                turn.turn
            else {
                continue;
            };
            let Some(bytes) = blobs.remove(turn.user_message.as_slice()) else {
                continue;
            };
            let Ok(user) = pb::UserMessage::decode(bytes) else {
                continue;
            };
            let Some(context) = user.selected_context else {
                continue;
            };
            for image in selections(&context) {
                let id = match image.source {
                    Source::Blob(raw, []) => BlobId::from_bytes(raw).ok(),
                    Source::Blob(raw, data) if BlobId::digest(data).as_bytes() != raw => None,
                    Source::Data(data) | Source::Blob(_, data) => {
                        if data.starts_with(b"data:") {
                            std::str::from_utf8(data)
                                .ok()
                                .and_then(|url| decode_base64_or_data_url(url, image.mime))
                                .and_then(|(_, bytes)| sources.add_bytes(bytes, &mut budget))
                        } else {
                            sources.add_bytes(data.to_vec(), &mut budget)
                        }
                    }
                    Source::Upload | Source::Missing => None,
                };
                if let Some(id) = id.filter(|_| !image.path.is_empty() && image.path.len() <= 4096)
                {
                    sources
                        .paths
                        .entry(image.path.to_owned())
                        .and_modify(|existing| {
                            if existing.as_ref() != Some(&id) {
                                *existing = None;
                            }
                        })
                        .or_insert(Some(id));
                }
            }
        }
        sources
    }

    fn add_history(&mut self, image: &pb::ConversationHistoryImageContent, budget: &mut usize) {
        if *budget == 0 {
            return;
        }
        if let Some((_, data)) =
            decode_base64_or_data_url(&image.data, image.mime_type.as_deref().unwrap_or_default())
        {
            self.add_bytes(data, budget);
        }
    }

    fn add_bytes(&mut self, bytes: Vec<u8>, budget: &mut usize) -> Option<BlobId> {
        sniff_image_mime(&bytes)?;
        let id = BlobId::digest(&bytes);
        if !self.data.contains_key(&id) {
            *budget = budget.checked_sub(bytes.len())?;
            self.data.insert(id.clone(), Cow::Owned(bytes));
        }
        Some(id)
    }

    pub(super) fn permits_previous(&self, source: &ImageSource) -> bool {
        match source {
            ImageSource::Digest(_) => true,
            ImageSource::Attachment(path) => !self.paths.contains_key(path),
        }
    }

    pub(super) fn get(&self, source: &ImageSource) -> Option<&[u8]> {
        let id = match source {
            ImageSource::Digest(id) => id,
            ImageSource::Attachment(path) => self.paths.get(path)?.as_ref()?,
        };
        self.data.get(id).map(AsRef::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(value: Vec<u8>) -> pb::PreFetchedBlob {
        pb::PreFetchedBlob {
            id: BlobId::digest(&value).as_bytes().to_vec(),
            value,
        }
    }

    fn turn(path: &str, data: &[u8]) -> [pb::PreFetchedBlob; 2] {
        let user = blob(
            pb::UserMessage {
                selected_context: Some(pb::SelectedContext {
                    selected_images: vec![pb::SelectedImage {
                        path: path.into(),
                        data_or_blob_id: Some(pb::selected_image::DataOrBlobId::Data(
                            data.to_vec(),
                        )),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }
            .encode_to_vec(),
        );
        let turn = blob(
            pb::ConversationTurnStructure {
                turn: Some(
                    pb::conversation_turn_structure::Turn::AgentConversationTurn(
                        pb::AgentConversationTurnStructure {
                            user_message: user.id.clone(),
                            ..Default::default()
                        },
                    ),
                ),
            }
            .encode_to_vec(),
        );
        [turn, user]
    }

    #[test]
    fn attachment_paths_require_an_unambiguous_chain_of_verified_blobs() {
        let path = "attached/photo.gif";
        let mut state = pb::ConversationStateStructure::default();
        let mut blobs = turn(path, b"GIF89a").to_vec();
        let source = ImageSource::Attachment(path.into());
        assert!(Attachments::collect(&state, &blobs, None)
            .get(&source)
            .is_none());
        state.turns.push(blobs[0].id.clone());
        assert_eq!(
            Attachments::collect(&state, &blobs, None).get(&source),
            Some(b"GIF89a".as_slice())
        );
        blobs.extend(turn(path, b"GIF89aother"));
        state.turns.push(blobs[2].id.clone());
        assert!(Attachments::collect(&state, &blobs, None)
            .get(&source)
            .is_none());
        state.turns.pop();
        blobs[1].value.push(0);
        assert!(Attachments::collect(&state, &blobs, None)
            .get(&source)
            .is_none());
    }
}
