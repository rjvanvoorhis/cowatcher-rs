//! Media a room can watch: identified by an opaque fingerprint that clients
//! compute from their local file.

use crate::time::Millis;
use std::fmt;
use thiserror::Error;

/// Why a media value was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MediaError {
    #[error("media fingerprint is empty")]
    EmptyFingerprint,
    #[error("media fingerprint contains {0:?}; only visible ASCII is allowed")]
    FingerprintInvalidChar(char),
    #[error("media fingerprint has {len} characters; the maximum is {max}")]
    FingerprintTooLong { len: usize, max: usize },
    #[error("media title is empty")]
    EmptyTitle,
    #[error("media title contains a control character")]
    TitleControlChar,
    #[error("media title has {len} characters; the maximum is {max}")]
    TitleTooLong { len: usize, max: usize },
    #[error("media duration must be greater than zero")]
    ZeroDuration,
}

/// An opaque media identifier: trimmed, non-empty, visible ASCII only, at most
/// [`MediaFingerprint::MAX_CHARS`] characters.
///
/// # Examples
///
/// ```
/// use domain::media::MediaFingerprint;
///
/// let fp = MediaFingerprint::parse(" sha256:abc ")?;
/// assert_eq!(fp.as_str(), "sha256:abc");
/// assert_eq!(fp.to_string(), "sha256:abc");
/// # Ok::<(), domain::media::MediaError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaFingerprint(String);

impl MediaFingerprint {
    /// The longest allowed fingerprint, in characters.
    pub const MAX_CHARS: usize = 128;

    /// Trims `input` and checks it.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::media::MediaFingerprint;
    ///
    /// assert!(MediaFingerprint::parse(&"a".repeat(128)).is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// [`MediaError::EmptyFingerprint`], [`MediaError::FingerprintInvalidChar`],
    /// and [`MediaError::FingerprintTooLong`], checked in that order:
    ///
    /// ```
    /// use domain::media::{MediaError, MediaFingerprint};
    ///
    /// assert_eq!(MediaFingerprint::parse(" "), Err(MediaError::EmptyFingerprint));
    /// assert_eq!(
    ///     MediaFingerprint::parse("a b"),
    ///     Err(MediaError::FingerprintInvalidChar(' ')),
    /// );
    /// assert_eq!(
    ///     MediaFingerprint::parse(&"a".repeat(129)),
    ///     Err(MediaError::FingerprintTooLong { len: 129, max: 128 }),
    /// );
    /// ```
    pub fn parse(input: &str) -> Result<Self, MediaError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(MediaError::EmptyFingerprint);
        }
        if let Some(bad) = trimmed.chars().find(|c| !c.is_ascii_graphic()) {
            return Err(MediaError::FingerprintInvalidChar(bad));
        }
        let len = trimmed.chars().count();
        if len > Self::MAX_CHARS {
            return Err(MediaError::FingerprintTooLong {
                len,
                max: Self::MAX_CHARS,
            });
        }
        Ok(MediaFingerprint(trimmed.to_owned()))
    }

    /// The fingerprint text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MediaFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A human-readable title: trimmed, non-empty, no control characters, at most
/// [`MediaTitle::MAX_CHARS`] characters.
///
/// # Examples
///
/// ```
/// use domain::media::MediaTitle;
///
/// assert_eq!(MediaTitle::parse(" Movie ")?.as_str(), "Movie");
/// assert_eq!(MediaTitle::parse("Movie")?.to_string(), "Movie");
/// # Ok::<(), domain::media::MediaError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MediaTitle(String);

impl MediaTitle {
    /// The longest allowed title, in characters.
    pub const MAX_CHARS: usize = 200;

    /// Trims `input` and checks it.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::media::MediaTitle;
    ///
    /// assert!(MediaTitle::parse(&"é".repeat(200)).is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// [`MediaError::EmptyTitle`], [`MediaError::TitleControlChar`], and
    /// [`MediaError::TitleTooLong`], checked in that order:
    ///
    /// ```
    /// use domain::media::{MediaError, MediaTitle};
    ///
    /// assert_eq!(MediaTitle::parse(""), Err(MediaError::EmptyTitle));
    /// assert_eq!(MediaTitle::parse("a\nb"), Err(MediaError::TitleControlChar));
    /// assert_eq!(
    ///     MediaTitle::parse(&"a".repeat(201)),
    ///     Err(MediaError::TitleTooLong { len: 201, max: 200 }),
    /// );
    /// ```
    pub fn parse(input: &str) -> Result<Self, MediaError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(MediaError::EmptyTitle);
        }
        if trimmed.chars().any(char::is_control) {
            return Err(MediaError::TitleControlChar);
        }
        let len = trimmed.chars().count();
        if len > Self::MAX_CHARS {
            return Err(MediaError::TitleTooLong {
                len,
                max: Self::MAX_CHARS,
            });
        }
        Ok(MediaTitle(trimmed.to_owned()))
    }

    /// The title text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MediaTitle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A watchable item: fingerprint, title, and a non-zero duration.
///
/// # Examples
///
/// ```
/// use domain::media::{MediaFingerprint, MediaItem, MediaTitle};
/// use domain::time::Millis;
///
/// let item = MediaItem::new(
///     MediaFingerprint::parse("sha256:abc")?,
///     MediaTitle::parse("Movie")?,
///     Millis(5_400_000),
/// )?;
/// assert_eq!(item.fingerprint().as_str(), "sha256:abc");
/// assert_eq!(item.title().as_str(), "Movie");
/// assert_eq!(item.duration(), Millis(5_400_000));
/// # Ok::<(), domain::media::MediaError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItem {
    fingerprint: MediaFingerprint,
    title: MediaTitle,
    duration: Millis,
}

impl MediaItem {
    /// Builds an item.
    ///
    /// # Errors
    ///
    /// [`MediaError::ZeroDuration`] if `duration` is zero:
    ///
    /// ```
    /// use domain::media::{MediaError, MediaFingerprint, MediaItem, MediaTitle};
    /// use domain::time::Millis;
    ///
    /// let result = MediaItem::new(
    ///     MediaFingerprint::parse("a")?,
    ///     MediaTitle::parse("b")?,
    ///     Millis(0),
    /// );
    /// assert_eq!(result, Err(MediaError::ZeroDuration));
    /// # Ok::<(), MediaError>(())
    /// ```
    pub fn new(
        fingerprint: MediaFingerprint,
        title: MediaTitle,
        duration: Millis,
    ) -> Result<Self, MediaError> {
        if duration == Millis(0) {
            return Err(MediaError::ZeroDuration);
        }
        Ok(MediaItem {
            fingerprint,
            title,
            duration,
        })
    }

    /// The item's identity.
    #[must_use]
    pub fn fingerprint(&self) -> &MediaFingerprint {
        &self.fingerprint
    }

    /// The display title.
    #[must_use]
    pub fn title(&self) -> &MediaTitle {
        &self.title
    }

    /// The length of the media; always greater than zero.
    #[must_use]
    pub fn duration(&self) -> Millis {
        self.duration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_boundaries() {
        assert!(MediaTitle::parse(&"a".repeat(200)).is_ok());
        assert_eq!(
            MediaTitle::parse(&"a".repeat(201)),
            Err(MediaError::TitleTooLong { len: 201, max: 200 })
        );
        assert!(MediaFingerprint::parse(&"a".repeat(128)).is_ok());
        assert_eq!(
            MediaFingerprint::parse(&"a".repeat(129)),
            Err(MediaError::FingerprintTooLong { len: 129, max: 128 })
        );
    }
}
