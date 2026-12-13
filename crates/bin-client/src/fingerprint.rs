//! Stopgap media fingerprint until `adapter-fingerprint` (roadmap 5): the
//! file's size. Byte-identical copies always match; a different file of
//! the same size would too, which the real fingerprint fixes.

use app::client::ports::{FingerprintError, MediaFingerprinter};
use domain::media::MediaFingerprint;
use std::path::Path;

/// Fingerprints a file as `size:<bytes>`.
#[derive(Debug)]
pub struct SizeFingerprinter;

impl MediaFingerprinter for SizeFingerprinter {
    async fn fingerprint(&self, path: &Path) -> Result<MediaFingerprint, FingerprintError> {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|e| FingerprintError(format!("{}: {e}", path.display())))?;
        MediaFingerprint::parse(&format!("size:{}", metadata.len()))
            .map_err(|e| FingerprintError(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fingerprints_a_file_by_size() {
        let path = std::env::temp_dir().join(format!("cowatcher-size-fp-{}", std::process::id()));
        tokio::fs::write(&path, vec![0_u8; 1_234]).await.unwrap();
        let result = SizeFingerprinter.fingerprint(&path).await;
        tokio::fs::remove_file(&path).await.unwrap();
        assert_eq!(result.unwrap().as_str(), "size:1234");
    }

    #[tokio::test]
    async fn a_missing_file_is_an_error_naming_the_path() {
        let path = Path::new("/no/such/cowatcher-file.mkv");
        let Err(FingerprintError(message)) = SizeFingerprinter.fingerprint(path).await else {
            panic!("expected an error");
        };
        assert!(message.contains("/no/such/cowatcher-file.mkv"), "{message}");
    }
}
