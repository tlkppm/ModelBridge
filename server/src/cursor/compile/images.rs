//! Resolves and persists images and blobs referenced by Cursor inputs.
use std::collections::HashMap;

use crate::{
    cursor::{
        protocol::{
            image::{decode_base64_or_data_url, image_mime, selections, Selection, Source},
            inference::MAX_DECOMPRESSED_REQUEST_BYTES,
            proto::agent::v1 as pb,
        },
        services::blob_sync::BlobSynchronizer,
    },
    model::ContentPart,
    store::BlobId,
    Error, Result,
};

pub async fn parts(
    message: &pb::UserMessage,
    text: String,
    blobs: &BlobSynchronizer,
) -> Result<Vec<ContentPart>> {
    let mut parts = vec![ContentPart::Text { text }];
    let Some(context) = &message.selected_context else {
        return Ok(parts);
    };
    let mut remaining = MAX_DECOMPRESSED_REQUEST_BYTES;
    for (index, selection) in unique_images(context).into_iter().enumerate() {
        if matches!(selection.source, Source::Upload) {
            return Err(Error::Protocol("The image upload has not been resolved by Grok Build. Please wait for the upload or attach the image again.".into()));
        }
        let part = selected_image(selection.source, selection.mime, blobs)
            .await
            .map_err(|error| {
                if !matches!(error, Error::Protocol(_)) {
                    return error;
                }
                tracing::warn!(index, "selected image could not be resolved");
                Error::Protocol(format!(
                    "Cannot read the attached image at position {}. Please attach it again.",
                    index + 1
                ))
            })?;
        if let ContentPart::Image { data, .. } = &part {
            remaining = remaining.checked_sub(data.len()).ok_or_else(|| {
                Error::Protocol("Attached images exceed the request size limit.".into())
            })?;
        }
        parts.push(part);
    }
    Ok(parts)
}

fn unique_images(context: &pb::SelectedContext) -> Vec<Selection<'_>> {
    let mut positions = HashMap::<&str, usize>::new();
    let mut images = Vec::<Selection<'_>>::new();
    for image in selections(context) {
        if !image.uuid.is_empty() {
            if let Some(&index) = positions.get(image.uuid) {
                if availability(&image.source) > availability(&images[index].source) {
                    images[index] = image;
                }
                continue;
            }
            positions.insert(image.uuid, images.len());
        }
        images.push(image);
    }
    images
}

fn availability(source: &Source<'_>) -> u8 {
    match source {
        Source::Missing | Source::Data([]) => 0,
        Source::Upload => 1,
        Source::Blob(_, []) => 2,
        Source::Data(_) | Source::Blob(_, _) => 3,
    }
}

async fn selected_image(
    source: Source<'_>,
    hint: &str,
    blobs: &BlobSynchronizer,
) -> Result<ContentPart> {
    let data = match source {
        Source::Data(data) => data.to_vec(),
        Source::Blob(raw, data) => {
            let id = BlobId::from_bytes(raw)?;
            if data.is_empty() {
                blobs
                    .get_from_client(&id, std::time::Duration::from_secs(15))
                    .await?
                    .ok_or_else(|| Error::Protocol("selected image Blob is missing".into()))?
            } else {
                blobs.cache_received(&id, data).await?;
                data.to_vec()
            }
        }
        Source::Upload | Source::Missing => {
            return Err(Error::Protocol("missing image source".into()))
        }
    };
    if data.starts_with(b"data:") {
        let (mime_type, data) = std::str::from_utf8(&data)
            .ok()
            .and_then(|url| decode_base64_or_data_url(url, hint))
            .ok_or_else(|| Error::Protocol("invalid inline image".into()))?;
        return Ok(ContentPart::Image { mime_type, data });
    }
    let mime_type =
        image_mime(&data, hint).ok_or_else(|| Error::Protocol("invalid image content".into()))?;
    Ok(ContentPart::Image { mime_type, data })
}
