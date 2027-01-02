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

fn read_jpeg_exif_orientation(path: &Path) -> Option<u16> {
    let mut f = File::open(path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    let b = &buf[..n];
    if b.len() < 4 || b[0] != 0xFF || b[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            return None;
        }
        let marker = b[i + 1];
        if marker == 0xD9 || marker == 0xDA {
            return None;
        }
        let seg_len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if seg_len < 2 || i + 2 + seg_len > b.len() {
            return None;
        }
        if marker == 0xE1 && seg_len >= 14 && b.get(i + 4..i + 10) == Some(b"Exif\0\0") {
            let tiff = &b[i + 10..i + 2 + seg_len];
            let le = match tiff.get(0..2)? {
                b"II" => true,
                b"MM" => false,
                _ => return None,
            };
            let ru16 = |off: usize| -> Option<u16> {
                let s = tiff.get(off..off + 2)?;
                Some(if le {
                    u16::from_le_bytes([s[0], s[1]])
                } else {
                    u16::from_be_bytes([s[0], s[1]])
                })
            };
            let ru32 = |off: usize| -> Option<u32> {
                let s = tiff.get(off..off + 4)?;
                Some(if le {
                    u32::from_le_bytes([s[0], s[1], s[2], s[3]])
                } else {
                    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
                })
            };
            let ifd = ru32(4)? as usize;
            let count = ru16(ifd)? as usize;
            for k in 0..count.min(128) {
                let ent = ifd + 2 + k * 12;
                if ent + 12 > tiff.len() {
                    break;
                }
                if ru16(ent)? == 0x0112 {
                    return ru16(ent + 8);
                }
            }
            return None;
        }
        i += 2 + seg_len;
    }
    None
}

fn apply_exif_orientation(img: image::DynamicImage, orientation: u16) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn decode_image_bounded(path: &Path) -> Result<image::DynamicImage, String> {
    let orientation = read_jpeg_exif_orientation(path).unwrap_or(1);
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
        let img = reader2.decode().map_err(|e| e.to_string())?;
        Ok(apply_exif_orientation(img, orientation))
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
    if let Some(parent) = path.parent() {
        crate::ops::ensure_no_symlink_components(parent).ok()?;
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
    let ext_path = crate::ops::to_extended_path(path);
    let meta = is_safe_local_regular_file(&ext_path).ok()?;
    if is_fast {
        if meta.len() <= MAX_THUMB_FILE_BYTES {
            if let Ok(img) = decode_image_bounded(&ext_path) {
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
        // Never fall back from a failed/oversized fast-image decode into Windows COM/WIC.
        return None;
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

/// Decodes text bytes handling UTF-8 BOM, UTF-16LE/BE BOM, and trailing truncated UTF-8 sequences.
pub(crate) fn decode_text_bytes(buf: &[u8], was_truncated: bool) -> Option<String> {
    if buf.len() >= 2 && buf[0] == 0xFF && buf[1] == 0xFE {
        let units: Vec<u16> = buf[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if buf.len() >= 2 && buf[0] == 0xFE && buf[1] == 0xFF {
        let units: Vec<u16> = buf[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    let probe_len = buf.len().min(4096);
    if buf[..probe_len].contains(&0) {
        return None;
    }
    let mut slice = buf;
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        slice = &slice[3..];
    }
    if was_truncated {
        // Trim an incomplete trailing UTF-8 sequence (1..=3 bytes) safely.
        let mut end = slice.len();
        let search_start = end.saturating_sub(4);
        if let Some(lead) = (search_start..end)
            .rev()
            .find(|&i| (slice[i] & 0xC0) != 0x80)
        {
            if let Err(e) = std::str::from_utf8(&slice[lead..end]) {
                if e.error_len().is_none() {
                    end = lead;
                }
            }
        }
        slice = &slice[..end];
    }
    Some(String::from_utf8_lossy(slice).into_owned())
}

pub fn load_preview(path: &Path) -> PreviewData {
    if crate::platform::is_unc_path(path) {
        return PreviewData::Error(String::from("Preview disabled on network UNC paths"));
    }
    if let Some(parent) = path.parent() {
        if crate::ops::ensure_no_symlink_components(parent).is_err() {
            return PreviewData::Error(String::from("Preview skipped for symlink / junction path"));
        }
    }
    let ext_path = crate::ops::to_extended_path(path);
    let sym_meta = match fs::symlink_metadata(&ext_path) {
        Ok(m) => m,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    if sym_meta.file_type().is_symlink() {
        return PreviewData::Error(String::from("Preview skipped for symlink / junction"));
    }
    if sym_meta.is_dir() {
        return PreviewData::Directory;
    }
    let meta = match is_safe_local_regular_file(&ext_path) {
        Ok(m) => m,
        Err(e) => return PreviewData::Error(e.to_string()),
    };

    let total_size = meta.len();
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let category = classify_extension(EntryKind::File, &ext);

    if crate::shell_icon::is_fast_image_thumb_ext(&ext) {
        if total_size > MAX_IMAGE_FILE_BYTES {
            return PreviewData::Binary { total_size, ext };
        }
        match decode_image_bounded(&ext_path) {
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

    let file = match File::open(&ext_path) {
        Ok(f) => f,
        Err(e) => return PreviewData::Error(e.to_string()),
    };

    let mut buf = Vec::with_capacity((total_size as usize).min(MAX_TEXT_BYTES));
    let read = match file.take(MAX_TEXT_BYTES as u64).read_to_end(&mut buf) {
        Ok(n) => n,
        Err(e) => return PreviewData::Error(e.to_string()),
    };
    let hit_byte_cap = total_size > read as u64;

    let Some(raw_text) = decode_text_bytes(&buf, hit_byte_cap) else {
        return PreviewData::Binary { total_size, ext };
    };
    let (capped, line_truncated) = cap_preview_text(&raw_text);
    let content = crate::entry::sanitize_preview_text(&capped);
    let truncated = line_truncated || hit_byte_cap;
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

    #[test]
    fn preview_blocks_unc_paths() {
        match load_preview(Path::new(r"\\evil-server\share\secret.txt")) {
            PreviewData::Error(msg) => assert!(msg.to_ascii_lowercase().contains("network")),
            other => panic!("expected UNC preview error, got {other:?}"),
        }
    }

    #[test]
    fn audit_regression_decode_boms_and_truncated_utf8() {
        // UTF-16LE BOM + "Hi"
        let le = [0xFF, 0xFE, b'H', 0x00, b'i', 0x00];
        assert_eq!(decode_text_bytes(&le, false).as_deref(), Some("Hi"));

        // UTF-16BE BOM + "Hi"
        let be = [0xFE, 0xFF, 0x00, b'H', 0x00, b'i'];
        assert_eq!(decode_text_bytes(&be, false).as_deref(), Some("Hi"));

        // UTF-8 BOM + "ok"
        let utf8_bom = [0xEF, 0xBB, 0xBF, b'o', b'k'];
        assert_eq!(decode_text_bytes(&utf8_bom, false).as_deref(), Some("ok"));

        // Truncated trailing 4-byte emoji after "ab" must trim cleanly with no U+FFFD.
        let mut trunc = b"ab".to_vec();
        trunc.extend_from_slice(&[0xF0, 0x9F, 0x98]);
        let decoded = decode_text_bytes(&trunc, true).expect("should decode");
        assert_eq!(decoded, "ab");
        assert!(!decoded.contains('\u{FFFD}'));
    }
}
