//! Production id generation: random room codes and reconnect tokens, counting member ids.

use app::server::ports::IdGenerator;
use domain::ids::{MemberId, ReconnectToken, RoomCode};
use rand::RngExt;
use std::sync::atomic::{AtomicU64, Ordering};

/// Random room codes from the thread-local generator; member ids count from 1.
#[derive(Debug, Default)]
pub struct ServerIds {
    members: AtomicU64,
}

impl ServerIds {
    pub fn new() -> Self {
        Self::default()
    }
}

impl IdGenerator for ServerIds {
    fn room_code(&self) -> RoomCode {
        let mut rng = rand::rng();
        RoomCode::from_alphabet_indices(std::array::from_fn(|_| {
            rng.random_range(0..RoomCode::ALPHABET.len())
        }))
    }

    fn member_id(&self) -> MemberId {
        MemberId(self.members.fetch_add(1, Ordering::Relaxed) + 1)
    }

    #[expect(
        clippy::expect_used,
        reason = "32 alphanumeric characters always parse"
    )]
    fn reconnect_token(&self) -> ReconnectToken {
        const TOKEN_ALPHABET: &[u8] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut rng = rand::rng();
        let token: String = (0..32)
            .map(|_| char::from(TOKEN_ALPHABET[rng.random_range(0..TOKEN_ALPHABET.len())]))
            .collect();
        ReconnectToken::parse(&token).expect("32 alphanumeric characters always parse")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        let ids = ServerIds::new();
        for _ in 0..100 {
            let code = ids.room_code();
            assert_eq!(RoomCode::parse(code.as_str()), Ok(code));
        }
    }

    #[test]
    fn tokens_parse_and_differ() {
        let ids = ServerIds::new();
        let tokens: std::collections::HashSet<_> =
            (0..100).map(|_| ids.reconnect_token()).collect();
        assert_eq!(tokens.len(), 100);
        assert!(tokens.iter().all(|t| t.as_str().len() == 32));
        assert!(
            tokens
                .iter()
                .all(|t| ReconnectToken::parse(t.as_str()).as_ref() == Ok(t))
        );
    }

    #[test]
    fn member_ids_count_from_one() {
        let ids = ServerIds::new();
        assert_eq!(ids.member_id(), MemberId(1));
        assert_eq!(ids.member_id(), MemberId(2));
        assert_eq!(ids.member_id(), MemberId(3));
    }
}
