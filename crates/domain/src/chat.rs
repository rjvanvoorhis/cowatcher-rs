//! Chat messages and the bounded history a room keeps.

use crate::ids::MemberId;
use crate::member::{DisplayName, Member};
use crate::time::ServerInstant;
use std::collections::VecDeque;
use std::fmt;
use std::num::NonZeroUsize;
use thiserror::Error;

/// Why a chat message was rejected.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ChatError {
    #[error("chat message is empty")]
    EmptyText,
    #[error("chat message has {len} characters; the maximum is {max}")]
    TextTooLong { len: usize, max: usize },
}

/// Message text: trimmed, non-empty, at most [`ChatText::MAX_CHARS`]
/// characters. Newlines are allowed.
///
/// # Examples
///
/// ```
/// use domain::chat::ChatText;
///
/// assert_eq!(ChatText::parse("  hi\nthere ")?.as_str(), "hi\nthere");
/// # Ok::<(), domain::chat::ChatError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatText(String);

impl ChatText {
    /// The longest allowed message, in characters.
    pub const MAX_CHARS: usize = 2000;

    /// Trims `input` and checks it.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::ChatText;
    ///
    /// assert!(ChatText::parse(&"a".repeat(2000)).is_ok());
    /// ```
    ///
    /// # Errors
    ///
    /// [`ChatError::EmptyText`] and [`ChatError::TextTooLong`]:
    ///
    /// ```
    /// use domain::chat::{ChatError, ChatText};
    ///
    /// assert_eq!(ChatText::parse(" \n "), Err(ChatError::EmptyText));
    /// assert_eq!(
    ///     ChatText::parse(&"a".repeat(2001)),
    ///     Err(ChatError::TextTooLong { len: 2001, max: 2000 }),
    /// );
    /// ```
    pub fn parse(input: &str) -> Result<Self, ChatError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(ChatError::EmptyText);
        }
        let len = trimmed.chars().count();
        if len > Self::MAX_CHARS {
            return Err(ChatError::TextTooLong {
                len,
                max: Self::MAX_CHARS,
            });
        }
        Ok(ChatText(trimmed.to_owned()))
    }

    /// The message text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A message's position in its room's chat; counts up from 1 and never
/// repeats, even after old messages drop out of the history.
///
/// # Examples
///
/// ```
/// use domain::chat::ChatSeq;
///
/// assert_eq!(ChatSeq(3).to_string(), "3");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChatSeq(pub u64);

impl fmt::Display for ChatSeq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// One chat message. The author's name is copied in so history survives the
/// author leaving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub seq: ChatSeq,
    pub author: MemberId,
    pub author_name: DisplayName,
    pub text: ChatText,
    pub sent_at: ServerInstant,
}

/// How many messages a room's history keeps.
// `unwrap` is evaluated at compile time; 500 is non-zero.
pub const CHAT_HISTORY_CAPACITY: NonZeroUsize = NonZeroUsize::new(500).unwrap();

/// The most recent messages of a room, oldest first, bounded by a capacity.
///
/// # Examples
///
/// ```
/// use domain::chat::{ChatHistory, ChatSeq, ChatText};
/// use domain::ids::MemberId;
/// use domain::member::{DisplayName, Member};
/// use domain::time::ServerInstant;
/// use std::num::NonZeroUsize;
///
/// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
/// let mut history = ChatHistory::new(NonZeroUsize::new(2).unwrap());
/// for text in ["a", "b", "c"] {
///     history.push(&ana, ChatText::parse(text)?, ServerInstant(10));
/// }
/// assert_eq!(history.len(), 2);
/// assert_eq!(history.messages().next().map(|m| m.seq), Some(ChatSeq(2)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHistory {
    capacity: NonZeroUsize,
    messages: VecDeque<ChatMessage>,
    next_seq: ChatSeq,
}

impl ChatHistory {
    /// An empty history; the first message gets `ChatSeq(1)`.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatHistory, CHAT_HISTORY_CAPACITY};
    ///
    /// let history = ChatHistory::new(CHAT_HISTORY_CAPACITY);
    /// assert!(history.is_empty());
    /// assert_eq!(history.capacity().get(), 500);
    /// ```
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        ChatHistory {
            capacity,
            messages: VecDeque::new(),
            next_seq: ChatSeq(1),
        }
    }

    /// Appends a message from `author`, dropping the oldest while over
    /// capacity, and returns a copy of the stored message.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatHistory, ChatSeq, ChatText, CHAT_HISTORY_CAPACITY};
    /// use domain::ids::MemberId;
    /// use domain::member::{DisplayName, Member};
    /// use domain::time::ServerInstant;
    ///
    /// let ana = Member { id: MemberId(1), name: DisplayName::parse("Ana")? };
    /// let mut history = ChatHistory::new(CHAT_HISTORY_CAPACITY);
    /// let message = history.push(&ana, ChatText::parse("hi")?, ServerInstant(5));
    /// assert_eq!(message.seq, ChatSeq(1));
    /// assert_eq!(message.author_name.as_str(), "Ana");
    /// assert_eq!(message.sent_at, ServerInstant(5));
    /// assert_eq!(history.len(), 1);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn push(&mut self, author: &Member, text: ChatText, at: ServerInstant) -> ChatMessage {
        let message = ChatMessage {
            seq: self.next_seq,
            author: author.id,
            author_name: author.name.clone(),
            text,
            sent_at: at,
        };
        self.next_seq = ChatSeq(self.next_seq.0.saturating_add(1));
        self.messages.push_back(message.clone());
        while self.messages.len() > self.capacity.get() {
            self.messages.pop_front();
        }
        message
    }

    /// The kept messages, oldest first.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatHistory, CHAT_HISTORY_CAPACITY};
    ///
    /// assert_eq!(ChatHistory::new(CHAT_HISTORY_CAPACITY).messages().count(), 0);
    /// ```
    pub fn messages(&self) -> impl Iterator<Item = &ChatMessage> + '_ {
        self.messages.iter()
    }

    /// How many messages are kept.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatHistory, CHAT_HISTORY_CAPACITY};
    ///
    /// assert_eq!(ChatHistory::new(CHAT_HISTORY_CAPACITY).len(), 0);
    /// ```
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether no messages are kept.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatHistory, CHAT_HISTORY_CAPACITY};
    ///
    /// assert!(ChatHistory::new(CHAT_HISTORY_CAPACITY).is_empty());
    /// ```
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// The most messages kept.
    ///
    /// # Examples
    ///
    /// ```
    /// use domain::chat::{ChatHistory, CHAT_HISTORY_CAPACITY};
    ///
    /// assert_eq!(ChatHistory::new(CHAT_HISTORY_CAPACITY).capacity(), CHAT_HISTORY_CAPACITY);
    /// ```
    #[must_use]
    pub fn capacity(&self) -> NonZeroUsize {
        self.capacity
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ana() -> Member {
        Member {
            id: MemberId(1),
            name: DisplayName::parse("Ana").unwrap(),
        }
    }

    #[test]
    fn length_boundaries() {
        assert!(ChatText::parse(&"a".repeat(2000)).is_ok());
        assert_eq!(
            ChatText::parse(&"a".repeat(2001)),
            Err(ChatError::TextTooLong {
                len: 2001,
                max: 2000
            })
        );
    }

    #[test]
    fn capacity_500_drops_oldest_and_keeps_counting() {
        let mut history = ChatHistory::new(CHAT_HISTORY_CAPACITY);
        let ana = ana();
        for _ in 0..501 {
            history.push(&ana, ChatText::parse("x").unwrap(), ServerInstant(0));
        }
        assert_eq!(history.len(), 500);
        assert_eq!(history.messages().next().unwrap().seq, ChatSeq(2));
        assert_eq!(history.messages().last().unwrap().seq, ChatSeq(501));
        history.push(&ana, ChatText::parse("x").unwrap(), ServerInstant(0));
        assert_eq!(history.messages().next().unwrap().seq, ChatSeq(3));
    }
}
