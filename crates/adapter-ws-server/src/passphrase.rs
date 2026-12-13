//! The server-wide passphrase a client must send in `hello`.

use std::fmt;

/// The passphrase every client must send in `hello`. Never blank. Its
/// `Debug` output hides the value, so logging it is safe.
///
/// # Examples
///
/// ```
/// use adapter_ws_server::{BlankPassphrase, Passphrase};
///
/// let p = Passphrase::new("correct horse")?;
/// assert!(p.admits(Some("correct horse")));
/// assert!(!p.admits(Some("correct horsE")));
/// assert!(!p.admits(Some("correct")));
/// assert!(!p.admits(Some("correct horse ")));
/// assert!(!p.admits(None));
/// assert_eq!(format!("{p:?}"), "Passphrase(..)");
/// # Ok::<(), BlankPassphrase>(())
/// ```
pub struct Passphrase(String);

/// A passphrase that is empty or only whitespace.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the passphrase must not be blank")]
pub struct BlankPassphrase;

impl Passphrase {
    /// Wraps `value` unchanged (no trimming).
    ///
    /// # Examples
    ///
    /// ```
    /// use adapter_ws_server::{BlankPassphrase, Passphrase};
    ///
    /// assert!(Passphrase::new("x").is_ok());
    /// assert_eq!(Passphrase::new("").err(), Some(BlankPassphrase));
    /// assert_eq!(Passphrase::new("  \t").err(), Some(BlankPassphrase));
    /// ```
    ///
    /// # Errors
    ///
    /// [`BlankPassphrase`] if `value` is empty or only whitespace.
    pub fn new(value: impl Into<String>) -> Result<Self, BlankPassphrase> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(BlankPassphrase);
        }
        Ok(Passphrase(value))
    }

    /// Whether `given` is exactly this passphrase. When the lengths match,
    /// every byte is compared, so timing reveals at most the length.
    #[must_use]
    pub fn admits(&self, given: Option<&str>) -> bool {
        given.is_some_and(|given| same_bytes(self.0.as_bytes(), given.as_bytes()))
    }
}

fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(..)")
    }
}
