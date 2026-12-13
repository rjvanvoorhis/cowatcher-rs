//! Client-side media fingerprint (client side, implements
//! `MediaFingerprinter`).
//!
//! Format: `cw1:<size>:<sha256-hex>`. `<size>` is the file length in bytes
//! (decimal, no leading zeros); the hash is 64 lowercase hex digits.
//!
//! The SHA-256 covers only the bytes of the sampled ranges, concatenated
//! in order (the size is not hashed). A file of at most `SAMPLES * CHUNK`
//! (16 MiB) is hashed whole. A larger file is sampled in `SAMPLES` ranges
//! of `CHUNK` bytes each, where range `i` starts at
//! `(size - CHUNK) * i / (SAMPLES - 1)` (integer division), so the first
//! starts at 0 and the last ends at `size`. A change to the hash or the
//! sampling gets a new prefix (`cw2`).

use app::client::ports::{FingerprintError, MediaFingerprinter};
use domain::media::MediaFingerprint;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;

/// Bytes per sampled range.
pub const CHUNK: u64 = 1 << 20;
/// Number of sampled ranges in a file larger than `SAMPLES * CHUNK`.
pub const SAMPLES: u64 = 16;

/// The byte ranges hashed for a file of `size` bytes, in hashing order.
///
/// ```
/// use adapter_fingerprint::sample_ranges;
/// const MIB: u64 = 1 << 20;
///
/// assert_eq!(sample_ranges(0), vec![0..0]);
/// assert_eq!(sample_ranges(3), vec![0..3]);
/// assert_eq!(sample_ranges(16 * MIB), vec![0..16 * MIB]);
///
/// let r = sample_ranges(16 * MIB + 1);
/// assert_eq!(r.len(), 16);
/// assert_eq!(r[0], 0..MIB);
/// assert_eq!(r[14], 14 * MIB..15 * MIB);
/// assert_eq!(r[15], 15 * MIB + 1..16 * MIB + 1);
///
/// let big = 10_u64 << 30;
/// let r = sample_ranges(big);
/// assert_eq!(r.len(), 16);
/// assert!(r.iter().all(|x| x.end - x.start == MIB));
/// assert_eq!(r[0].start, 0);
/// assert_eq!(r[15].end, big);
/// assert!(r.windows(2).all(|w| w[0].end <= w[1].start));
/// ```
#[must_use]
pub fn sample_ranges(size: u64) -> Vec<Range<u64>> {
    if size <= SAMPLES * CHUNK {
        return std::iter::once(0..size).collect();
    }
    let span = size - CHUNK;
    (0..SAMPLES)
        .map(|i| {
            // span * i / (SAMPLES - 1) <= span, so it always fits in u64.
            let start = u64::try_from(u128::from(span) * u128::from(i) / u128::from(SAMPLES - 1))
                .unwrap_or(span);
            start..start + CHUNK
        })
        .collect()
}

/// The fingerprint string of the file at `path` (blocking I/O).
///
/// # Errors
/// Any I/O error opening, seeking, or reading the file, and
/// `ErrorKind::UnexpectedEof` if it is shorter than its metadata said.
/// See the crate's integration tests.
pub fn fingerprint_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hasher = Sha256::new();
    let mut buf = vec![0_u8; 64 * 1024];
    for range in sample_ranges(size) {
        file.seek(SeekFrom::Start(range.start))?;
        {
            let mut part = (&mut file).take(range.end - range.start);
            loop {
                match part.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => hasher.update(&buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            if part.limit() != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the file is shorter than its size",
                ));
            }
        }
    }
    let hex = hasher.finalize().iter().fold(String::new(), |mut acc, b| {
        let _ = write!(acc, "{b:02x}");
        acc
    });
    Ok(format!("cw1:{size}:{hex}"))
}

/// Implements `MediaFingerprinter` with `fingerprint_file` on tokio's blocking pool.
#[derive(Debug, Clone, Copy, Default)]
pub struct SampledFingerprinter;

impl MediaFingerprinter for SampledFingerprinter {
    async fn fingerprint(&self, path: &Path) -> Result<MediaFingerprint, FingerprintError> {
        let owned = path.to_path_buf();
        let fingerprint = tokio::task::spawn_blocking(move || fingerprint_file(&owned))
            .await
            .map_err(|e| FingerprintError(format!("{}: {e}", path.display())))?
            .map_err(|e| FingerprintError(format!("{}: {e}", path.display())))?;
        MediaFingerprint::parse(&fingerprint).map_err(|e| FingerprintError(e.to_string()))
    }
}
