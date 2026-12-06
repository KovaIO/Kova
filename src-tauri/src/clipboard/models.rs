use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardContentType {
    Text,
    Image,
    Files,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub id: i64,
    pub content_type: ClipboardContentType,
    pub text_content: Option<String>,
    pub image_path: Option<String>,
    pub source_app: Option<String>,
    pub source_app_icon: Option<String>,
    pub source_app_path: Option<String>,
    pub image_width: Option<u32>,
    pub image_height: Option<u32>,
    pub image_size: Option<u64>,
    pub image_filename: Option<String>,
    pub created_at: i64,
    pub pinned: bool,
}

#[derive(Debug, Clone)]
pub struct SourceApp {
    pub name: String,
    pub path: String,
}

/// Image dedupe fingerprint; alpha excluded (it doesn't survive CF_DIB).
pub fn image_content_hash(bytes: &[u8], width: u32, height: u32) -> String {
    use sha2::{Digest, Sha256};

    let mut rgb = Vec::with_capacity(bytes.len() / 4 * 3);
    for px in bytes.chunks_exact(4) {
        rgb.extend_from_slice(&px[..3]);
    }

    let mut hasher = Sha256::new();
    hasher.update(&rgb);
    format!("{}x{}:{:x}", width, height, hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::image_content_hash;

    #[test]
    fn hash_ignores_alpha_but_not_pixels_or_dims() {
        let a: Vec<u8> = vec![10, 20, 30, 255, 40, 50, 60, 128];
        let mut b = a.clone();
        b[3] = 0;
        b[7] = 255;
        assert_eq!(image_content_hash(&a, 2, 1), image_content_hash(&b, 2, 1));

        let mut c = a.clone();
        c[0] = 11;
        assert_ne!(image_content_hash(&a, 2, 1), image_content_hash(&c, 2, 1));

        assert_ne!(image_content_hash(&a, 2, 1), image_content_hash(&a, 1, 2));
    }
}
