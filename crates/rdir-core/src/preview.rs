use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::path::Path;

use image::{ImageReader, Limits};

use crate::entry::{classify_extension, EntryKind, FileCategory};

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_PREVIEW_LINES: usize = 400;
const MAX_PREVIEW_LINE_CHARS: usize = 1_000;
const MAX_IMAGE_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_THUMB_FILE_BYTES: u64 = 15 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_IMAGE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
const MAX_THUMB_DIM: u32 = 512;

#[derive(Debug, Clone)]
pub struct ThumbnailData {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Decodes an embedded PNG byte slice into raw RGBA8 pixels (used for the app icon).
pub fn decode_png_rgba(bytes: &[u8]) -> Option<ThumbnailData> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    Some(ThumbnailData {
        width: rgba.width() as usize,
        height: rgba.height() as usize,
        rgba: rgba.into_raw(),
    })
}

/// Checks via `symlink_metadata` that `path` is a regular local file — rejecting symlinks,
/// named pipes/devices (which can hang forever), and OneDrive cloud-only placeholders.
pub fn is_safe_local_regular_file(path: &Path) -> io::Result<Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Not a regular local file",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
        const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;
        const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
        const CLOUD_MASK: u32 = FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
        if (meta.file_attributes() & CLOUD_MASK) != 0 {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "Cloud-only file (skipped to avoid auto-download)",
            ));
        }
    }
    Ok(meta)
}

fn decode_image_bounded(path: &Path) -> Result<image::DynamicImage, String> {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_DIM);
        limits.max_image_height = Some(MAX_IMAGE_DIM);
        limits.max_alloc = Some(MAX_IMAGE_ALLOC_BYTES);
        reader.limits(limits.clone());

        let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
        if w == 0 || h == 0 || w > MAX_IMAGE_DIM || h > MAX_IMAGE_DIM {
            return Err(format!("Image dimensions {w}×{h} exceed safety limit"));
        }

        let mut reader2 = ImageReader::open(path)
            .map_err(|e| e.to_string())?
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        reader2.limits(limits);
        reader2.decode().map_err(|e| e.to_string())
    }));
    match res {
        Ok(inner) => inner,
        Err(_) => Err(String::from("Image decoder panicked on malformed file")),
    }
}

pub fn load_thumbnail(path: &Path, max_dim: u32) -> Option<ThumbnailData> {
    if crate::platform::is_unc_path(path) {
        return None;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_fast = crate::shell_icon::is_fast_image_thumb_ext(&ext);
    let is_shell = crate::shell_icon::is_shell_thumbnail_ext(&ext);
    if !is_fast && !is_shell {
        return None;
    }
    let meta = is_safe_local_regular_file(path).ok()?;
    if is_fast {
        if meta.len() <= MAX_THUMB_FILE_BYTES {
            if let Ok(img) = decode_image_bounded(path) {
                let thumb = if img.width() > max_dim || img.height() > max_dim {
                    img.thumbnail(max_dim, max_dim)
                } else {
                    img
                };
                let rgba = thumb.to_rgba8();
                return Some(ThumbnailData {
                    width: rgba.width() as usize,
                    height: rgba.height() as usize,
                    rgba: rgba.into_raw(),
                });
            }
        }
        return crate::shell_icon::load_shell_thumbnail(path, max_dim);
    }
    // Videos and other shell-handled formats can be far larger than MAX_THUMB_FILE_BYTES
    // because the OS thumbnail provider reads only headers + a single keyframe.
    crate::shell_icon::load_shell_thumbnail(path, max_dim)
}

fn cap_preview_text(raw: &str) -> (String, bool) {
    let mut out = String::with_capacity(raw.len().min(MAX_TEXT_BYTES));
    let mut truncated = false;
    for (idx, line) in raw.lines().enumerate() {
        if idx >= MAX_PREVIEW_LINES {
            truncated = true;
            break;
        }
        if idx > 0 {
            out.push('\n');
        }
        for (char_count, ch) in line.chars().enumerate() {
            if char_count >= MAX_PREVIEW_LINE_CHARS {
                out.push('…');
                truncated = true;
                break;
            }
            out.push(ch);
        }
    }
    (out, truncated)
}

#[derive(Debug, Clone)]
pub enum PreviewData {
    None,
    Directory,
    Text {
        content: String,
        truncated: bool,
        total_size: u64,
    },
    Image {
        width: usize,
        height: usize,
        rgba: Vec<u8>,
        src_width: u32,
        src_height: u32,
        total_size: u64,
    },
    Binary {
        total_size: u64,
        ext: String,
    },
    Error(String),
}

pub fn load_preview(path: &Path) -> PreviewData {
    let sym_meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    if sym_meta.file_type().is_symlink() {
        return PreviewData::Error(String::from("Preview skipped for symlink / junction"));
    }
    if sym_meta.is_dir() {
        return PreviewData::Directory;
    }
    let meta = match is_safe_local_regular_file(path) {
        Ok(m) => m,
        Err(e) => return PreviewData::Error(e.to_string()),
    };

    let total_size = meta.len();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let category = classify_extension(EntryKind::File, &ext);

    if matches!(category, FileCategory::Image) && ext != "svg" && ext != "heic" && ext != "avif" {
        if total_size > MAX_IMAGE_FILE_BYTES {
            return PreviewData::Binary { total_size, ext };
        }
        match decode_image_bounded(path) {
            Ok(img) => {
                let src_width = img.width();
                let src_height = img.height();
                let thumb = if src_width > MAX_THUMB_DIM || src_height > MAX_THUMB_DIM {
                    img.thumbnail(MAX_THUMB_DIM, MAX_THUMB_DIM)
                } else {
                    img
                };
                let rgba = thumb.to_rgba8();
                return PreviewData::Image {
                    width: rgba.width() as usize,
                    height: rgba.height() as usize,
                    rgba: rgba.into_raw(),
                    src_width,
                    src_height,
                    total_size,
                };
            }
            Err(e) => return PreviewData::Error(format!("Image decode error: {e}")),
        }
    }

    if matches!(category, FileCategory::Video | FileCategory::Image) || ext == "pdf" {
        if let Some(thumb) = crate::shell_icon::load_shell_thumbnail(path, MAX_THUMB_DIM) {
            return PreviewData::Image {
                width: thumb.width,
                height: thumb.height,
                rgba: thumb.rgba,
                src_width: 0,
                src_height: 0,
                total_size,
            };
        }
    }

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) => return PreviewData::Error(e.to_string()),
    };

    let mut buf = vec![0u8; MAX_TEXT_BYTES];
    let read = match file.read(&mut buf) {
        Ok(n) => n,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    buf.truncate(read);

    // Quick binary sniff on the first 4 KB.
    let probe_len = buf.len().min(4096);
    if buf[..probe_len].contains(&0) {
        return PreviewData::Binary { total_size, ext };
    }

    let raw_text = String::from_utf8_lossy(&buf);
    let (content, line_truncated) = cap_preview_text(&raw_text);
    let truncated = line_truncated || total_size > read as u64;
    PreviewData::Text {
        content,
        truncated,
        total_size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn detects_text_and_binary_previews() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_prev_{nanos}"));
        fs::create_dir_all(&root).unwrap();

        let txt = root.join("hello.rs");
        fs::write(&txt, "fn main() {}\n").unwrap();
        match load_preview(&txt) {
            PreviewData::Text {
                content, truncated, ..
            } => {
                assert!(content.contains("fn main"));
                assert!(!truncated);
            }
            other => panic!("expected text preview, got {other:?}"),
        }

        let bin = root.join("data.bin");
        fs::write(&bin, [0u8, 1, 2, 3, 4]).unwrap();
        assert!(matches!(load_preview(&bin), PreviewData::Binary { .. }));

        // Long minified single-line text gets safely truncated.
        let minified = root.join("min.json");
        fs::write(&minified, "a".repeat(5_000)).unwrap();
        match load_preview(&minified) {
            PreviewData::Text {
                content, truncated, ..
            } => {
                assert!(truncated);
                assert!(content.chars().count() <= MAX_PREVIEW_LINE_CHARS + 1);
            }
            other => panic!("expected truncated text preview, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn decodes_image_thumbnail() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("rdir_thumb_{nanos}"));
        fs::create_dir_all(&root).unwrap();

        let png = root.join("sample.png");
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([64, 156, 255, 255]));
        img.save(&png).unwrap();

        let thumb = load_thumbnail(&png, 64).expect("thumbnail should decode");
        assert_eq!(thumb.width, 16);
        assert_eq!(thumb.height, 16);
        assert_eq!(thumb.rgba.len(), 16 * 16 * 4);

        let _ = fs::remove_dir_all(&root);
    }
}
