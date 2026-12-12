//! Members of a room and their display names.

use crate::ids::MemberId;
use std::fmt;
use thiserror::Error;

/// Why a display name was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MemberError {
    #[error("display name is empty")]
    EmptyName,
    #[error("display name contains a control character")]
    NameControlChar,
    #[error("display name has {len} characters; the maximum is {max}")]
    NameTooLong { len: usize, max: usize },
}

/// A trimmed, non-empty name of at most [`DisplayName::MAX_CHARS`]
/// characters with no control characters.
///
/// # Examples
///
/// ```
/// use domain::member::DisplayName;
///
/// let name = DisplayName::parse("  Ana  ")?;
/// assert_eq!(name.as_str(), "Ana");
/// assert_eq!(name.to_string(), "Ana");
/// # Ok::<(), domain::member::MemberError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayName(String);

impl DisplayName {
    /// The longest allowed name, in characters (not bytes).
    pub const MAX_CHARS: usize = 32;

    /// Trims `input` and checks it.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::member::DisplayName;
    ///
    /// assert!(DisplayName::parse(&"é".repeat(32)).is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// [`MemberError::EmptyName`], [`MemberError::NameControlChar`], and
    /// [`MemberError::NameTooLong`], checked in that order:
    ///
    /// ```
    /// use domain::member::{DisplayName, MemberError};
    ///
    /// assert_eq!(DisplayName::parse("   "), Err(MemberError::EmptyName));
    /// assert_eq!(DisplayName::parse("a\u{7}b"), Err(MemberError::NameControlChar));
    /// assert_eq!(
    ///     DisplayName::parse(&"a".repeat(33)),
    ///     Err(MemberError::NameTooLong { len: 33, max: 32 }),
    /// );
    /// ```
    pub fn parse(input: &str) -> Result<Self, MemberError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(MemberError::EmptyName);
        }
        if trimmed.chars().any(char::is_control) {
            return Err(MemberError::NameControlChar);
        }
        let len = trimmed.chars().count();
        if len > Self::MAX_CHARS {
            return Err(MemberError::NameTooLong {
                len,
                max: Self::MAX_CHARS,
            });
        }
        Ok(DisplayName(trimmed.to_owned()))
    }

    /// The trimmed name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DisplayName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A person in a room. Plain data.
///
/// # Examples
///
/// ```
/// use domain::ids::MemberId;
/// use domain::member::{DisplayName, Member};
///
/// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
/// assert_eq!(ana.name.as_str(), "Ana");
/// # Ok::<(), domain::member::MemberError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: MemberId,
    pub name: DisplayName,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_boundaries() {
        assert!(DisplayName::parse(&"a".repeat(32)).is_ok());
        assert_eq!(
            DisplayName::parse(&"a".repeat(33)),
            Err(MemberError::NameTooLong { len: 33, max: 32 })
        );
        // chars, not bytes
        assert!(DisplayName::parse(&"é".repeat(32)).is_ok());
    }
}
