//! Converts between canonical Messages and Cursor checkpoint message data.

mod decode;
mod encode;

pub use decode::{decode, decode_pending};
pub(super) use decode::{decode_with_images, ImageSource};
pub(super) use encode::{encode_root, projected_roots};
pub use encode::{stable_messages, staged_final, staged_tool_round};

const REPLAY_ENVELOPE_PREFIX: &str = "cursor-byok:v1:";

#[cfg(test)]
mod tests;
