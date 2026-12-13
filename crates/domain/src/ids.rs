//! Identifiers: the join code of a room and the id of a member.

use std::fmt;
use thiserror::Error;

/// Why a string isn't a valid room code.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RoomCodeError {
    #[error("{0:?} is not allowed in a room code")]
    InvalidChar(char),
    #[error("a room code has 6 characters, found {found}")]
    WrongLength { found: usize },
}

/// The short code people share to join a room: six characters from
/// [`RoomCode::ALPHABET`], canonically uppercase.
///
/// # Examples
///
/// ```
/// use domain::ids::RoomCode;
///
/// let code = RoomCode::parse("k7q-2xm")?;
/// assert_eq!(code.as_str(), "K7Q2XM");
/// assert_eq!(code.to_string(), "K7Q2XM");
/// # Ok::<(), domain::ids::RoomCodeError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RoomCode(String);

impl RoomCode {
    /// The characters a code may use: no `I`, `O`, `0`, or `1`.
    pub const ALPHABET: &'static str = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    /// The number of characters in a code.
    pub const LEN: usize = 6;

    /// Parses a code a person typed: dashes and whitespace are dropped and
    /// letters are uppercased.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::RoomCode;
    ///
    /// assert_eq!(RoomCode::parse(" k7q 2xm ")?.as_str(), "K7Q2XM");
    /// # Ok::<(), domain::ids::RoomCodeError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`RoomCodeError::InvalidChar`] for a character outside the alphabet
    /// (checked first), and [`RoomCodeError::WrongLength`] otherwise if there
    /// aren't exactly six characters:
    ///
    /// ```
    /// use domain::ids::{RoomCode, RoomCodeError};
    ///
    /// assert_eq!(RoomCode::parse("K7Q2X0"), Err(RoomCodeError::InvalidChar('0')));
    /// assert_eq!(RoomCode::parse("K7Q2X"), Err(RoomCodeError::WrongLength { found: 5 }));
    /// ```
    pub fn parse(input: &str) -> Result<RoomCode, RoomCodeError> {
        let cleaned: String = input
            .chars()
            .filter(|c| *c != '-' && !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if let Some(bad) = cleaned.chars().find(|c| !Self::ALPHABET.contains(*c)) {
            return Err(RoomCodeError::InvalidChar(bad));
        }
        let found = cleaned.chars().count();
        if found != Self::LEN {
            return Err(RoomCodeError::WrongLength { found });
        }
        Ok(RoomCode(cleaned))
    }

    /// Builds a code from alphabet positions; each index is taken modulo the
    /// alphabet's length, so this cannot fail.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::RoomCode;
    ///
    /// assert_eq!(RoomCode::from_alphabet_indices([0, 1, 2, 3, 4, 31]).as_str(), "ABCDE9");
    /// assert_eq!(RoomCode::from_alphabet_indices([32, 33, 0, 0, 0, 0]).as_str(), "ABAAAA");
    /// ```
    #[must_use]
    pub fn from_alphabet_indices(indices: [usize; RoomCode::LEN]) -> RoomCode {
        let alphabet = Self::ALPHABET.as_bytes();
        let code = indices
            .iter()
            .map(|i| char::from(alphabet[i % alphabet.len()]))
            .collect();
        RoomCode(code)
    }

    /// The canonical code text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RoomCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identifies a member within the server's lifetime.
///
/// # Examples
///
/// ```
/// use domain::ids::MemberId;
///
/// assert_eq!(MemberId(7).to_string(), "7");
/// assert!(MemberId(1) < MemberId(2));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MemberId(pub u64);

impl fmt::Display for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Identifies one connection's hold on a member's seat. The adapter mints one
/// per connection (from a counter); `domain` and use cases never mint them.
///
/// # Examples
///
/// ```
/// use domain::ids::LinkId;
///
/// assert_eq!(LinkId(3).to_string(), "3");
/// assert!(LinkId(1) < LinkId(2));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkId(pub u64);

impl fmt::Display for LinkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Why a string isn't a valid reconnect token.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TokenError {
    #[error("reconnect token is empty")]
    Empty,
    #[error("reconnect token contains {0:?}; only visible ASCII is allowed")]
    InvalidChar(char),
    #[error("reconnect token has {len} characters; the maximum is {max}")]
    TooLong { len: usize, max: usize },
}

/// Proof of identity for rejoining a room: opaque, trimmed, non-empty, visible
/// ASCII, at most [`ReconnectToken::MAX_CHARS`] characters.
///
/// Tokens are minted by the server's `IdGenerator` and only compared, never
/// generated, here. `Debug` is redacted so a token never reaches logs.
///
/// # Examples
///
/// ```
/// use domain::ids::ReconnectToken;
///
/// let token = ReconnectToken::parse(" abc123 ")?;
/// assert_eq!(token.as_str(), "abc123");
/// assert_eq!(format!("{token:?}"), "ReconnectToken(..)");
/// # Ok::<(), domain::ids::TokenError>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ReconnectToken(String);

impl ReconnectToken {
    /// The longest allowed token, in characters.
    pub const MAX_CHARS: usize = 64;

    /// Trims `input` and checks it.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::ids::ReconnectToken;
    ///
    /// assert!(ReconnectToken::parse(&"a".repeat(64)).is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// [`TokenError::Empty`], [`TokenError::InvalidChar`], and
    /// [`TokenError::TooLong`], checked in that order:
    ///
    /// ```
    /// use domain::ids::{ReconnectToken, TokenError};
    ///
    /// assert_eq!(ReconnectToken::parse(" "), Err(TokenError::Empty));
    /// assert_eq!(ReconnectToken::parse("a b"), Err(TokenError::InvalidChar(' ')));
    /// assert_eq!(
    ///     ReconnectToken::parse(&"a".repeat(65)),
    ///     Err(TokenError::TooLong { len: 65, max: 64 }),
    /// );
    /// ```
    pub fn parse(input: &str) -> Result<Self, TokenError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(TokenError::Empty);
        }
        if let Some(bad) = trimmed.chars().find(|c| !c.is_ascii_graphic()) {
            return Err(TokenError::InvalidChar(bad));
        }
        let len = trimmed.chars().count();
        if len > Self::MAX_CHARS {
            return Err(TokenError::TooLong {
                len,
                max: Self::MAX_CHARS,
            });
        }
        Ok(ReconnectToken(trimmed.to_owned()))
    }

    /// The token text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ReconnectToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ReconnectToken(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_table() {
        let ok = [
            ("K7Q2XM", "K7Q2XM"),
            ("k7q-2xm", "K7Q2XM"),
            (" K7Q 2XM ", "K7Q2XM"),
        ];
        for (input, want) in ok {
            assert_eq!(RoomCode::parse(input).unwrap().as_str(), want, "{input}");
        }
        let err = [
            ("!!", RoomCodeError::InvalidChar('!')),
            ("K7Q2X", RoomCodeError::WrongLength { found: 5 }),
            ("K7Q2XMM", RoomCodeError::WrongLength { found: 7 }),
            ("K7Q2X0", RoomCodeError::InvalidChar('0')),
            ("K7Q2XI", RoomCodeError::InvalidChar('I')),
        ];
        for (input, want) in err {
            assert_eq!(RoomCode::parse(input), Err(want), "{input}");
        }
    }

    #[test]
    fn from_indices_table() {
        assert_eq!(
            RoomCode::from_alphabet_indices([0, 1, 2, 3, 4, 31]).as_str(),
            "ABCDE9"
        );
        assert_eq!(
            RoomCode::from_alphabet_indices([32, 33, 0, 0, 0, 0]).as_str(),
            "ABAAAA"
        );
    }
}
