//! Resolves and persists images and blobs referenced by Cursor inputs.
use crate::{
    cursor::{protocol::proto::agent::v1 as pb, services::blob_sync::BlobSynchronizer},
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
    if let Some(context) = &message.selected_context {
        for (index, image) in context.selected_images.iter().enumerate() {
            let part = selected_image(image, blobs).await.map_err(|error| {
                if !matches!(error, Error::Protocol(_)) {
                    return error;
                }
                tracing::warn!(
                    index,
                    count = context.selected_images.len(),
                    has_source = image.data_or_blob_id.is_some(),
                    "selected image could not be resolved"
                );
                Error::Protocol(format!(
                    "Cannot read the attached image at position {}. Please attach it again.",
                    index + 1
                ))
            })?;
            parts.push(part);
        }
    }
    Ok(parts)
}

async fn selected_image(
    image: &pb::SelectedImage,
    blobs: &BlobSynchronizer,
) -> Result<ContentPart> {
    use pb::selected_image::DataOrBlobId;

    let mime_type = image.mime_type.trim();
    if !mime_type.starts_with("image/") || mime_type.len() == "image/".len() {
        return Err(Error::Protocol("invalid image type".into()));
    }
    let data = match image.data_or_blob_id.as_ref() {
        Some(DataOrBlobId::Data(data)) => data.clone(),
        Some(DataOrBlobId::BlobId(raw_id)) => read_attachment(blobs, raw_id).await?,
        Some(DataOrBlobId::BlobIdWithData(value)) if value.data.is_empty() => {
            read_attachment(blobs, &value.blob_id).await?
        }
        Some(DataOrBlobId::BlobIdWithData(value)) => {
            blobs
                .cache_received(&BlobId::from_bytes(&value.blob_id)?, &value.data)
                .await?;
            value.data.clone()
        }
        None => return Err(Error::Protocol("missing image source".into())),
    };
    if data.is_empty() {
        return Err(Error::Protocol("selected image data is empty".into()));
    }
    Ok(ContentPart::Image {
        mime_type: mime_type.into(),
        data,
    })
}

async fn read_attachment(blobs: &BlobSynchronizer, raw_id: &[u8]) -> Result<Vec<u8>> {
    let id = BlobId::from_bytes(raw_id)?;
    blobs
        .get_with_timeout(&id, std::time::Duration::from_secs(15))
        .await?
        .ok_or_else(|| Error::Protocol("selected image Blob is missing".into()))
}
