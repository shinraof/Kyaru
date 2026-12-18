use std::collections::HashSet;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use image::{ImageFormat, ImageReader};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::remote_fetch::{FetchError, MAX_BINARY_BYTES};

const MAX_IMAGE_DIMENSION: u32 = 16_384;

const FORMAT_TABLE: &[(ImageFormat, &str, &str)] = &[
    (ImageFormat::Jpeg, "jpg", "image/jpeg"),
    (ImageFormat::Png, "png", "image/png"),
    (ImageFormat::WebP, "webp", "image/webp"),
    (ImageFormat::Gif, "gif", "image/gif"),
];

#[derive(Clone)]
pub struct CoverStore {
    dir: PathBuf,
}

impl CoverStore {
    pub fn new(dir: impl AsRef<Path>) -> Result<Self, FetchError> {
        let dir = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn validate_image_bytes(bytes: &[u8]) -> Result<(&'static str, &'static str), FetchError> {
        if bytes.is_empty() {
            return Err(FetchError::InvalidImage("Empty image payload".to_string()));
        }
        if bytes.len() > MAX_BINARY_BYTES {
            return Err(FetchError::PayloadTooLarge {
                limit: MAX_BINARY_BYTES,
            });
        }

        let fmt = image::guess_format(bytes).map_err(|e| {
            FetchError::InvalidImage(format!("Unrecognized image format: {e}"))
        })?;
        let (_, ext, mime) = FORMAT_TABLE
            .iter()
            .find(|(f, _, _)| *f == fmt)
            .ok_or_else(|| {
                FetchError::InvalidImage(format!("Unsupported image format: {fmt:?}"))
            })?;

        let (width, height) = ImageReader::with_format(Cursor::new(bytes), fmt)
            .into_dimensions()
            .map_err(|e| FetchError::InvalidImage(format!("Corrupt image header: {e}")))?;

        if width == 0 || height == 0 || width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION
        {
            return Err(FetchError::InvalidImage(format!(
                "Image dimensions {width}x{height} out of bounds"
            )));
        }

        Ok((*ext, *mime))
    }

    pub fn bytes_to_preview_data_url(bytes: &[u8]) -> Result<String, FetchError> {
        let (_, mime) = Self::validate_image_bytes(bytes)?;
        let b64 = BASE64_STANDARD.encode(bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    }

    pub fn store_bytes(&self, bytes: &[u8]) -> Result<String, FetchError> {
        let (ext, _) = Self::validate_image_bytes(bytes)?;

        let digest = Sha256::digest(bytes);
        let sha_hex = format!("{digest:x}");
        let target = self.dir.join(format!("{sha_hex}.{ext}"));

        if !target.exists() {
            let tmp = self
                .dir
                .join(format!(".tmp-{}-{}.{ext}", sha_hex, Uuid::new_v4()));
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &target)?;
        }

        Ok(sha_hex)
    }

    pub fn prune_unreferenced(&self, referenced_sha256s: &HashSet<String>) -> Result<usize, FetchError> {
        let mut removed = 0usize;
        for entry in std::fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if is_valid_sha256_hex(stem) && !referenced_sha256s.contains(stem) {
                std::fs::remove_file(&path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn read_cover(&self, sha256: &str) -> Result<Option<(Vec<u8>, &'static str)>, FetchError> {
        if !is_valid_sha256_hex(sha256) {
            return Err(FetchError::InvalidImage(
                "Invalid cover SHA-256 identifier".to_string(),
            ));
        }

        for (_, ext, mime) in FORMAT_TABLE {
            let path = self.dir.join(format!("{sha256}.{ext}"));
            if path.is_file() {
                let bytes = std::fs::read(&path)?;
                return Ok(Some((bytes, *mime)));
            }
        }
        Ok(None)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn list_all_covers(&self) -> Result<Vec<(String, String, Vec<u8>)>, FetchError> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for entry in std::fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(filename) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let ext_lower = ext.to_ascii_lowercase();
            let valid_ext = FORMAT_TABLE.iter().any(|(_, known_ext, _)| *known_ext == ext_lower);
            if valid_ext && is_valid_sha256_hex(stem) && seen.insert(stem.to_string()) {
                let bytes = std::fs::read(&path)?;
                out.push((stem.to_string(), filename.to_string(), bytes));
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    pub fn read_cover_data_url(&self, sha256: &str) -> Result<Option<String>, FetchError> {
        let Some((bytes, mime)) = self.read_cover(sha256)? else {
            return Ok(None);
        };
        let b64 = BASE64_STANDARD.encode(&bytes);
        Ok(Some(format!("data:{mime};base64,{b64}")))
    }
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use tempfile::tempdir;

    fn make_valid_png() -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(4, 4, Rgba([100, 120, 240, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, ImageFormat::Png)
            .expect("encode png");
        buf.into_inner()
    }

    #[test]
    fn cover_store_sniffs_magic_bytes_deduplicates_and_rejects_non_images() {
        let dir = tempdir().expect("tempdir");
        let store = CoverStore::new(dir.path().join("covers")).expect("new cover store");

        let png = make_valid_png();
        let sha1 = store.store_bytes(&png).expect("store valid png");
        let sha2 = store.store_bytes(&png).expect("deduplicate valid png");
        assert_eq!(sha1, sha2);
        assert_eq!(sha1.len(), 64);

        let (read_bytes, mime) = store
            .read_cover(&sha1)
            .expect("read cover")
            .expect("cover exists");
        assert_eq!(mime, "image/png");
        assert_eq!(read_bytes, png);

        let data_url = store
            .read_cover_data_url(&sha1)
            .expect("data url")
            .expect("some");
        assert!(data_url.starts_with("data:image/png;base64,"));

        // Reject HTML/SVG/arbitrary payloads even if someone claims it's a cover.
        assert!(matches!(
            store.store_bytes(b"<html><body>Not an image</body></html>"),
            Err(FetchError::InvalidImage(_))
        ));
        assert!(matches!(
            store.store_bytes(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>"),
            Err(FetchError::InvalidImage(_))
        ));

        // Reject path traversal in read_cover.
        assert!(matches!(
            store.read_cover("../etc/passwd"),
            Err(FetchError::InvalidImage(_))
        ));

        let preview = CoverStore::bytes_to_preview_data_url(&png).expect("preview data url");
        assert!(preview.starts_with("data:image/png;base64,"));

        let mut keep = HashSet::new();
        assert_eq!(store.prune_unreferenced(&keep).expect("prune"), 1);
        assert!(store.read_cover(&sha1).expect("read after prune").is_none());

        let sha_kept = store.store_bytes(&png).expect("re-store");
        keep.insert(sha_kept.clone());
        assert_eq!(store.prune_unreferenced(&keep).expect("prune kept"), 0);
        assert!(store.read_cover(&sha_kept).expect("read kept").is_some());
    }
}
