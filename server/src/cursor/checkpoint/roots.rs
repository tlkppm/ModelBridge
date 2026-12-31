//! Maintains stable append-only Cursor root messages.
use crate::{cursor::checkpoint::messages, model::CanonicalMessage, store::BlobId, Error, Result};

use super::CheckpointBuilder;

#[derive(Clone)]
pub(super) struct RootFrontier {
    pub(super) ids: Vec<BlobId>,
    pub(super) generated: Vec<BlobId>,
    pub(super) base_count: usize,
}

impl CheckpointBuilder {
    pub(super) async fn project_roots(
        &mut self,
        messages: &[CanonicalMessage],
    ) -> Result<Vec<BlobId>> {
        let mut projected = messages::projected_roots(&self.instructions, messages)?;
        self.ensure_roots()?;
        let roots = self
            .roots
            .as_mut()
            .ok_or_else(|| Error::Protocol("Cursor root frontier was not initialized".into()))?;
        let previous_count = roots.base_count + roots.generated.len();
        if projected.len() < previous_count {
            return Err(Error::Protocol(format!(
                "Cursor stable history shrank from {} to {} messages",
                previous_count,
                projected.len()
            )));
        }
        if let (Some(current), Some(system)) = (roots.ids.first_mut(), projected.first()) {
            let encoded = messages::encode_root(system, &self.model)?;
            if *current != BlobId::digest(&encoded) {
                *current = self.sync.persist(&encoded, &[]).await?;
            }
        }
        for (index, message) in projected.iter_mut().enumerate().skip(roots.base_count) {
            let fingerprint = BlobId::digest(&serde_json::to_vec(message)?);
            if let Some(expected) = roots.generated.get(index - roots.base_count) {
                if expected != &fingerprint {
                    return Err(Error::Protocol(format!(
                        "Cursor stable root changed at index {index}"
                    )));
                }
                continue;
            }
            self.store
                .hydrate_tool_images(std::slice::from_mut(message))
                .await?;
            let encoded = messages::encode_root(message, &self.model)?;
            roots.ids.push(self.sync.persist(&encoded, &[]).await?);
            roots.generated.push(fingerprint);
        }
        Ok(roots.ids.clone())
    }

    pub(super) fn ensure_roots(&mut self) -> Result<&mut RootFrontier> {
        if self.roots.is_none() {
            let ids = self
                .base
                .root_prompt_messages_json
                .iter()
                .map(|id| BlobId::from_bytes(id))
                .collect::<Result<Vec<_>>>()?;
            self.roots = Some(RootFrontier {
                base_count: ids.len(),
                ids,
                generated: Vec::new(),
            });
        }
        self.roots
            .as_mut()
            .ok_or_else(|| Error::Protocol("Cursor root frontier was not initialized".into()))
    }

    pub(super) async fn replace_roots(
        &mut self,
        messages: &[CanonicalMessage],
    ) -> Result<Vec<BlobId>> {
        let mut projected = messages::projected_roots(&self.instructions, messages)?;
        self.store.hydrate_tool_images(&mut projected).await?;
        self.ensure_roots()?;
        let previous_system = self
            .roots
            .as_ref()
            .and_then(|roots| roots.ids.first())
            .cloned();
        let mut ids = Vec::with_capacity(projected.len());
        for (index, root) in projected.iter().enumerate() {
            let encoded = messages::encode_root(root, &self.model)?;
            let message = encoded.as_slice();
            if index == 0
                && previous_system
                    .as_ref()
                    .is_some_and(|id| *id == BlobId::digest(message))
            {
                ids.push(previous_system.clone().expect("checked system root"));
            } else {
                ids.push(self.sync.persist(message, &[]).await?);
            }
        }
        self.roots = Some(RootFrontier {
            base_count: ids.len(),
            ids: ids.clone(),
            generated: Vec::new(),
        });
        Ok(ids)
    }
}
