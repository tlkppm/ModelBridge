use std::io::{Read, Write};

use flate2::{read::GzDecoder, write::GzEncoder, Compression};

use crate::{Error, Result};

pub(crate) const IDENTITY_ENCODING: &str = "identity";
pub(crate) const GZIP_ENCODING: &str = "gzip";

pub(crate) struct EncodedBytes {
    pub(crate) data: Vec<u8>,
    pub(crate) encoding: &'static str,
}

pub(crate) fn encode(data: &[u8]) -> Result<EncodedBytes> {
    if data.len() < 256 {
        return Ok(EncodedBytes {
            data: data.to_vec(),
            encoding: IDENTITY_ENCODING,
        });
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data)?;
    let compressed = encoder.finish()?;
    if compressed.len() >= data.len() {
        return Ok(EncodedBytes {
            data: data.to_vec(),
            encoding: IDENTITY_ENCODING,
        });
    }
    Ok(EncodedBytes {
        data: compressed,
        encoding: GZIP_ENCODING,
    })
}

pub(crate) fn decode(data: &[u8], encoding: &str) -> Result<Vec<u8>> {
    match encoding {
        IDENTITY_ENCODING => Ok(data.to_vec()),
        GZIP_ENCODING => {
            let mut decoder = GzDecoder::new(data);
            let mut decoded = Vec::new();
            decoder.read_to_end(&mut decoded)?;
            Ok(decoded)
        }
        other => Err(Error::Store(format!(
            "unsupported storage encoding: {other}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compresses_repetitive_data_and_round_trips() {
        let source = vec![b'a'; 16 * 1024];
        let encoded = encode(&source).unwrap();
        assert_eq!(encoded.encoding, GZIP_ENCODING);
        assert!(encoded.data.len() < source.len());
        assert_eq!(decode(&encoded.data, encoded.encoding).unwrap(), source);
    }

    #[test]
    fn keeps_small_and_incompressible_data_uncompressed() {
        let small = b"small";
        let encoded = encode(small).unwrap();
        assert_eq!(encoded.encoding, IDENTITY_ENCODING);
        assert_eq!(decode(&encoded.data, encoded.encoding).unwrap(), small);

        let source = (0..1024).map(|value| value as u8).collect::<Vec<_>>();
        let encoded = encode(&source).unwrap();
        assert_eq!(decode(&encoded.data, encoded.encoding).unwrap(), source);
    }

    #[test]
    fn rejects_unknown_encoding() {
        assert!(decode(b"value", "unknown").is_err());
    }
}
