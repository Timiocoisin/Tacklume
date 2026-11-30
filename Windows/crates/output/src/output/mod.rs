//! Unified output: copy / encode / save / pin-handoff (pin = return owned image for PoC-06 path).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::clipboard::{copy_image, ClipboardOptions, ClipboardStats};
use crate::encode::{encode_bytes, encode_to_file, EncodeOptions, EncodeStats, ImageFormat};
use crate::image::OwnedImage;

static NAME_SEQ: AtomicU32 = AtomicU32::new(0);

#[derive(Debug)]
pub enum OutputError {
    Msg(String),
}

impl std::fmt::Display for OutputError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OutputError::Msg(s) => write!(f, "{s}"),
        }
    }
}

impl From<String> for OutputError {
    fn from(s: String) -> Self {
        OutputError::Msg(s)
    }
}

pub fn copy_image_out(
    image: &OwnedImage,
    opts: ClipboardOptions,
) -> Result<ClipboardStats, OutputError> {
    copy_image(image, opts).map_err(OutputError::from)
}

pub fn encode_image_out(
    image: &OwnedImage,
    opts: &EncodeOptions,
) -> Result<(Vec<u8>, EncodeStats), OutputError> {
    encode_bytes(image, opts).map_err(OutputError::from)
}

pub fn save_image_out(
    image: &OwnedImage,
    path: &Path,
    opts: &EncodeOptions,
) -> Result<EncodeStats, OutputError> {
    encode_to_file(image, path, opts).map_err(OutputError::from)
}

/// Pin handoff: returns the same owned buffer (caller creates pin window). No desktop tex.
pub fn pin_image_out(image: &OwnedImage) -> OwnedImage {
    let mut img = image.clone();
    img.source_type = crate::image::SourceType::PinOwned;
    img
}

pub fn auto_name(dir: &Path, ext: &str) -> PathBuf {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = NAME_SEQ.fetch_add(1, Ordering::SeqCst);
    // Human-readable local stamp approximation from unix ms + seq for uniqueness
    let name = format!("Tacklume_{now}_{seq:03}.{ext}");
    dir.join(name)
}

pub fn default_clipboard_combo() -> ClipboardOptions {
    // Minimal sufficient: CF_DIB (compat) + PNG (alpha apps). DIBV5 optional.
    ClipboardOptions {
        dib: true,
        dibv5: true,
        png: true,
        ..Default::default()
    }
}

pub fn format_from_ext(path: &Path) -> ImageFormat {
    path.extension()
        .and_then(|e| e.to_str())
        .map(ImageFormat::parse)
        .unwrap_or(ImageFormat::Png)
}
