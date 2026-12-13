//! The window's pure model: the setup form and its validation, the screens
//! the window shows, and the text helpers. No egui types here, so all of it is
//! tested without a window.

use app::client::session::{ClientInput, Notice};
use domain::ids::{RoomCode, RoomCodeError};
use domain::media::MediaItem;
use domain::member::{DisplayName, MemberError};
use domain::playback::Phase;
use domain::time::Millis;
use domain::view::RoomView;
use std::path::{Path, PathBuf};

/// What the window asks the session side to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    /// Create (no `join`) or join a room with this file.
    Start(Start),
    /// Play, pause, or chat (`ClientInput::Request(..)` / `ClientInput::Chat(..)`).
    Input(ClientInput),
    /// Leave the room (the window stays open).
    Leave,
}

/// A validated request to create or join a room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub name: DisplayName,
    /// The room to join; `None` creates a room.
    pub join: Option<RoomCode>,
    pub file: PathBuf,
    /// Trimmed; starts with `ws://` or `wss://`.
    pub server: String,
    /// `None` when the field was empty.
    pub passphrase: Option<String>,
}

/// The setup form as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupForm {
    pub name: String,
    /// Join a room (true) or create one (false).
    pub join: bool,
    pub code: String,
    pub file: Option<PathBuf>,
    /// The server's address (`ws://` or `wss://`).
    pub server: String,
    /// Empty means the server has none.
    pub passphrase: String,
}

/// Which setup field a problem is shown under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupField {
    Name,
    Code,
    File,
    Server,
}

/// One thing wrong with the setup form.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupProblem {
    #[error("{}", name_problem(.0))]
    Name(MemberError),
    #[error("{}", code_problem(.0))]
    Code(RoomCodeError),
    #[error("Choose the file to watch")]
    NoFile,
    #[error("{} is not a file", .0.display())]
    NotAFile(PathBuf),
    #[error("Enter an address starting with wss:// or ws://")]
    Server,
}

fn name_problem(e: &MemberError) -> String {
    match e {
        MemberError::EmptyName => "Enter your name".to_owned(),
        MemberError::NameControlChar => "Your name can't contain control characters".to_owned(),
        MemberError::NameTooLong { len, max } => {
            format!("Use at most {max} characters; this has {len}")
        }
    }
}

fn code_problem(e: &RoomCodeError) -> String {
    match e {
        RoomCodeError::InvalidChar(c) => format!("{c:?} can't be in a room code"),
        RoomCodeError::WrongLength { found: 0 } => "Enter the room code".to_owned(),
        RoomCodeError::WrongLength { found } => {
            format!(
                "A room code has {} characters; this has {found}",
                RoomCode::LEN
            )
        }
    }
}

impl SetupProblem {
    /// The field this problem is shown under.
    ///
    /// # Examples
    ///
    /// ```
    /// use adapter_ui_egui::{SetupField, SetupProblem};
    ///
    /// assert_eq!(SetupProblem::NoFile.field(), SetupField::File);
    /// assert!(SetupProblem::Server.to_string().starts_with("Enter an address"));
    /// ```
    #[must_use]
    pub fn field(&self) -> SetupField {
        match self {
            SetupProblem::Name(_) => SetupField::Name,
            SetupProblem::Code(_) => SetupField::Code,
            SetupProblem::NoFile | SetupProblem::NotAFile(_) => SetupField::File,
            SetupProblem::Server => SetupField::Server,
        }
    }
}

/// The host (and port) of a server address, for the collapsed Connection
/// row: the text after `://` up to the first `/`. `None` when that is empty.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::server_host;
///
/// assert_eq!(server_host("wss://a.ts.net/ws"), Some("a.ts.net"));
/// assert_eq!(server_host(" ws://127.0.0.1:7878/ws "), Some("127.0.0.1:7878"));
/// assert_eq!(server_host("a.ts.net"), Some("a.ts.net"));
/// assert_eq!(server_host("wss://"), None);
/// assert_eq!(server_host(""), None);
/// ```
#[must_use]
pub fn server_host(server: &str) -> Option<&str> {
    let server = server.trim();
    let rest = server.split_once("://").map_or(server, |(_, rest)| rest);
    let host = rest.split_once('/').map_or(rest, |(host, _)| host);
    (!host.is_empty()).then_some(host)
}

impl SetupForm {
    /// Checks the form and builds the request. `is_file` is passed in so this
    /// stays pure (the window passes `Path::is_file`). The room code is only
    /// checked when joining.
    ///
    /// # Examples
    ///
    /// ```
    /// use adapter_ui_egui::SetupForm;
    /// use std::path::PathBuf;
    ///
    /// let form = SetupForm {
    ///     name: "Ana".into(),
    ///     join: true,
    ///     code: "k7q-2xm".into(),
    ///     file: Some(PathBuf::from("film.mkv")),
    ///     server: "wss://example.ts.net/ws".into(),
    ///     passphrase: String::new(),
    /// };
    /// let start = form.validate(|_| true).unwrap();
    /// assert_eq!(start.join.unwrap().as_str(), "K7Q2XM");
    /// assert_eq!(start.passphrase, None);
    ///
    /// // Creating ignores the code.
    /// let create = SetupForm { join: false, ..form };
    /// assert_eq!(create.validate(|_| true).unwrap().join, None);
    /// ```
    ///
    /// # Errors
    ///
    /// Every problem at once ([`SetupProblem`]), so the window can show each under its field:
    ///
    /// ```
    /// use adapter_ui_egui::{SetupForm, SetupProblem};
    /// use std::path::PathBuf;
    ///
    /// let form = SetupForm { join: true, ..SetupForm::default() };
    /// let problems = form.validate(|_| true).unwrap_err();
    /// assert!(matches!(problems[..], [
    ///     SetupProblem::Name(_),
    ///     SetupProblem::Code(_),
    ///     SetupProblem::NoFile,
    ///     SetupProblem::Server,
    /// ]));
    ///
    /// let form = SetupForm {
    ///     name: "Ana".into(),
    ///     file: Some(PathBuf::from("missing.mkv")),
    ///     server: "ws://h/ws".into(),
    ///     ..SetupForm::default()
    /// };
    /// assert_eq!(
    ///     form.validate(|_| false).unwrap_err(),
    ///     vec![SetupProblem::NotAFile(PathBuf::from("missing.mkv"))],
    /// );
    ///
    /// let form = SetupForm {
    ///     name: "Ana".into(),
    ///     file: Some(PathBuf::from("film.mkv")),
    ///     server: "https://x".into(),
    ///     ..SetupForm::default()
    /// };
    /// assert_eq!(form.validate(|_| true).unwrap_err(), vec![SetupProblem::Server]);
    /// ```
    pub fn validate(&self, is_file: impl Fn(&Path) -> bool) -> Result<Start, Vec<SetupProblem>> {
        let mut problems = Vec::new();
        let name = DisplayName::parse(&self.name)
            .map_err(|e| problems.push(SetupProblem::Name(e)))
            .ok();
        let join = if self.join {
            RoomCode::parse(&self.code)
                .map_err(|e| problems.push(SetupProblem::Code(e)))
                .ok()
        } else {
            None
        };
        let file = match &self.file {
            None => {
                problems.push(SetupProblem::NoFile);
                None
            }
            Some(path) if !is_file(path) => {
                problems.push(SetupProblem::NotAFile(path.clone()));
                None
            }
            Some(path) => Some(path.clone()),
        };
        let server = self.server.trim();
        let scheme_ok = |scheme: &str| {
            server.len() > scheme.len()
                && server.is_char_boundary(scheme.len())
                && server[..scheme.len()].eq_ignore_ascii_case(scheme)
        };
        let server = if scheme_ok("ws://") || scheme_ok("wss://") {
            Some(server.to_owned())
        } else {
            problems.push(SetupProblem::Server);
            None
        };
        let passphrase = (!self.passphrase.is_empty()).then(|| self.passphrase.clone());
        match (name, file, server) {
            (Some(name), Some(file), Some(server)) if problems.is_empty() => Ok(Start {
                name,
                join,
                file,
                server,
                passphrase,
            }),
            _ => Err(problems),
        }
    }
}

/// Why the last start failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    /// As the session produced it; shown as is.
    pub message: String,
    /// Connecting (or the passphrase) failed, so the Connection section opens.
    pub connecting: bool,
}

/// What the window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// The form; `failure` is why the last start failed.
    Setup { failure: Option<StartFailure> },
    /// Connecting and creating or joining.
    Starting,
    /// In a room.
    Room(RoomScreen),
    /// The session ended; `failed` when it ended in an error.
    Ended { message: String, failed: bool },
}

impl Default for Screen {
    fn default() -> Self {
        Screen::Setup { failure: None }
    }
}

/// A snapshot of the room for the window, built from the session's accessors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomScreen {
    pub code: String,
    /// In join order.
    pub members: Vec<MemberRow>,
    /// Oldest first.
    pub chat: Vec<ChatLine>,
    pub online: bool,
    /// The active item's phase is `Playing`.
    pub playing: bool,
    pub position: Option<Millis>,
    /// The active item's duration.
    pub duration: Option<Millis>,
    /// The active item's title.
    pub title: Option<String>,
    /// An active item exists and isn't the local file.
    pub mismatch: bool,
    /// The latest notice's text.
    pub status: Option<String>,
}

/// One row of the members list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    pub name: String,
    pub host: bool,
    pub me: bool,
    pub connected: bool,
}

/// One line of chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLine {
    pub name: String,
    pub text: String,
}

impl RoomScreen {
    /// Builds the snapshot. `active_is_local` is the session's answer to
    /// "does the local file match the active item".
    #[must_use]
    pub fn new(
        view: &RoomView,
        online: bool,
        position: Option<Millis>,
        active_is_local: bool,
        status: Option<String>,
    ) -> RoomScreen {
        let members = view
            .members()
            .iter()
            .map(|member| MemberRow {
                name: member.name.to_string(),
                host: member.id == view.host(),
                me: member.id == view.me(),
                connected: view.is_connected(member.id),
            })
            .collect();
        let chat = view
            .chat()
            .iter()
            .map(|message| ChatLine {
                name: message.author_name.to_string(),
                text: message.text.as_str().to_owned(),
            })
            .collect();
        let active = view.active();
        let item = active.and_then(|active| {
            view.media()
                .iter()
                .find(|item| item.fingerprint() == active.fingerprint())
        });
        RoomScreen {
            code: view.code().to_string(),
            members,
            chat,
            online,
            playing: active
                .is_some_and(|active| matches!(active.playback().phase(), Phase::Playing { .. })),
            position,
            duration: item.map(MediaItem::duration),
            title: item.map(|item| item.title().to_string()),
            mismatch: active.is_some() && !active_is_local,
            status,
        }
    }
}

/// The status-line text for a notice; `None` for chat, which the chat list shows.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::notice_text;
/// use app::client::session::Notice;
///
/// assert_eq!(notice_text(&Notice::Rejoined).as_deref(), Some("Reconnected"));
/// ```
#[must_use]
pub fn notice_text(notice: &Notice) -> Option<String> {
    match notice {
        Notice::Chat(_) => None,
        Notice::Rejected(rejection) => Some(format!("The server refused: {}", rejection.message)),
        Notice::MediaMismatch { .. } => {
            Some("The room switched to a different file; your player is held paused".to_owned())
        }
        Notice::ConnectionLost => Some("Connection lost; reconnecting\u{2026} (paused)".to_owned()),
        Notice::Rejoined => Some("Reconnected".to_owned()),
        Notice::NotConnected => Some("Not connected; that wasn't sent".to_owned()),
        Notice::MemberDropped { member } => Some(format!("{} lost their connection", member.name)),
        Notice::MemberBack { member } => Some(format!("{} is back", member.name)),
    }
}

/// A position as `m:ss` (under an hour) or `h:mm:ss`; seconds are floored.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::clock_text;
/// use domain::time::Millis;
///
/// assert_eq!(clock_text(Millis(59_999)), "0:59");
/// assert_eq!(clock_text(Millis(3_600_000)), "1:00:00");
/// ```
#[must_use]
pub fn clock_text(at: Millis) -> String {
    let total = at.0 / 1_000;
    let (hours, minutes, seconds) = (total / 3_600, total / 60 % 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Which of the 8 avatar colors a display name gets: FNV-1a (32-bit) over
/// its UTF-8 bytes, modulo 8. Stable across runs and Rust releases (not
/// `DefaultHasher`), and keyed on the name, not the member id, so a person
/// keeps their color from one room to the next.
///
/// ```
/// use adapter_ui_egui::avatar_slot;
///
/// assert_eq!(avatar_slot("Ana"), 5);
/// assert_eq!(avatar_slot("Bo"), 6);
/// assert_eq!(avatar_slot("Zoë"), 4);
/// assert_eq!(avatar_slot(""), 5);
/// ```
#[must_use]
pub fn avatar_slot(name: &str) -> usize {
    let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    // 8 divides 256, so the low byte mod 8 is the hash mod 8: no cast.
    usize::from(hash.to_le_bytes()[0] % 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use app::client::ports::{RejectReason, Rejection};
    use domain::chat::{ChatMessage, ChatSeq, ChatText};
    use domain::ids::MemberId;
    use domain::media::{MediaFingerprint, MediaTitle};
    use domain::member::Member;
    use domain::playback::PlaybackState;
    use domain::room::{ActiveMedia, Revision};
    use domain::time::ServerInstant;
    use domain::view::RoomViewParts;

    fn member(id: u64, name: &str) -> Member {
        Member {
            id: MemberId(id),
            name: DisplayName::parse(name).unwrap(),
        }
    }

    fn view(playing: bool, active: bool) -> RoomView {
        let film = MediaFingerprint::parse("film").unwrap();
        let item = MediaItem::new(
            film.clone(),
            MediaTitle::parse("Film").unwrap(),
            Millis(5_400_000),
        )
        .unwrap();
        let state = if playing {
            PlaybackState::playing(Millis(0), ServerInstant(0), Millis(5_400_000)).unwrap()
        } else {
            PlaybackState::paused(Millis(0), Millis(5_400_000)).unwrap()
        };
        RoomView::new(RoomViewParts {
            code: RoomCode::parse("K7Q2XM").unwrap(),
            me: MemberId(2),
            host: MemberId(1),
            revision: Revision(1),
            members: vec![member(1, "Ana"), member(2, "Bo")],
            disconnected: vec![MemberId(1)],
            media: vec![item],
            active: active.then(|| ActiveMedia::new(film, state)),
            chat: vec![ChatMessage {
                seq: ChatSeq(1),
                author: MemberId(1),
                author_name: DisplayName::parse("Ana").unwrap(),
                text: ChatText::parse("hi").unwrap(),
                sent_at: ServerInstant(5),
            }],
        })
        .unwrap()
    }

    #[test]
    fn valid_create_has_no_join() {
        let form = SetupForm {
            name: "Ana".into(),
            join: false,
            code: "garbage".into(),
            file: Some(PathBuf::from("f.mkv")),
            server: "ws://h/ws".into(),
            passphrase: String::new(),
        };
        let start = form.validate(|_| true).unwrap();
        assert_eq!(start.join, None);
        assert_eq!(start.name.as_str(), "Ana");
        assert_eq!(start.file, PathBuf::from("f.mkv"));
    }

    #[test]
    fn valid_join_parses_the_code() {
        let form = SetupForm {
            name: "Bo".into(),
            join: true,
            code: "k7q-2xm".into(),
            file: Some(PathBuf::from("f.mkv")),
            server: "ws://h/ws".into(),
            passphrase: String::new(),
        };
        let start = form.validate(|_| true).unwrap();
        assert_eq!(start.join, Some(RoomCode::parse("K7Q2XM").unwrap()));
    }

    #[test]
    fn an_empty_join_form_reports_every_problem() {
        let form = SetupForm {
            join: true,
            ..SetupForm::default()
        };
        let problems = form.validate(|_| true).unwrap_err();
        assert_eq!(
            problems,
            vec![
                SetupProblem::Name(MemberError::EmptyName),
                SetupProblem::Code(RoomCodeError::WrongLength { found: 0 }),
                SetupProblem::NoFile,
                SetupProblem::Server,
            ]
        );
    }

    #[test]
    fn a_missing_file_is_not_a_file() {
        let form = SetupForm {
            name: "Ana".into(),
            file: Some(PathBuf::from("nope.mkv")),
            server: "ws://h/ws".into(),
            ..SetupForm::default()
        };
        assert_eq!(
            form.validate(|_| false).unwrap_err(),
            vec![SetupProblem::NotAFile(PathBuf::from("nope.mkv"))]
        );
    }

    #[test]
    fn problems_read_in_the_fields_voice() {
        let rows: [(SetupProblem, SetupField, &str); 9] = [
            (
                SetupProblem::Name(MemberError::EmptyName),
                SetupField::Name,
                "Enter your name",
            ),
            (
                SetupProblem::Name(MemberError::NameControlChar),
                SetupField::Name,
                "Your name can't contain control characters",
            ),
            (
                SetupProblem::Name(MemberError::NameTooLong { len: 40, max: 32 }),
                SetupField::Name,
                "Use at most 32 characters; this has 40",
            ),
            (
                SetupProblem::Code(RoomCodeError::InvalidChar('!')),
                SetupField::Code,
                "'!' can't be in a room code",
            ),
            (
                SetupProblem::Code(RoomCodeError::WrongLength { found: 0 }),
                SetupField::Code,
                "Enter the room code",
            ),
            (
                SetupProblem::Code(RoomCodeError::WrongLength { found: 3 }),
                SetupField::Code,
                "A room code has 6 characters; this has 3",
            ),
            (
                SetupProblem::NoFile,
                SetupField::File,
                "Choose the file to watch",
            ),
            (
                SetupProblem::NotAFile(PathBuf::from("x.mkv")),
                SetupField::File,
                "x.mkv is not a file",
            ),
            (
                SetupProblem::Server,
                SetupField::Server,
                "Enter an address starting with wss:// or ws://",
            ),
        ];
        for (problem, field, text) in rows {
            assert_eq!(problem.field(), field, "{text}");
            assert_eq!(problem.to_string(), text);
        }
    }

    fn form_with_server(server: &str) -> SetupForm {
        SetupForm {
            name: "Ana".into(),
            file: Some(PathBuf::from("f.mkv")),
            server: server.into(),
            ..SetupForm::default()
        }
    }

    #[test]
    fn server_urls() {
        let rows: [(&str, Option<&str>); 8] = [
            ("wss://a.ts.net/ws", Some("wss://a.ts.net/ws")),
            ("  ws://127.0.0.1:7878/ws  ", Some("ws://127.0.0.1:7878/ws")),
            ("WSS://A/ws", Some("WSS://A/ws")),
            ("", None),
            ("   ", None),
            ("wss://", None),
            ("https://a.ts.net/ws", None),
            ("a.ts.net", None),
        ];
        for (input, expected) in rows {
            let result = form_with_server(input).validate(|_| true);
            match expected {
                Some(server) => assert_eq!(result.unwrap().server, server, "{input:?}"),
                None => assert_eq!(result.unwrap_err(), vec![SetupProblem::Server], "{input:?}"),
            }
        }
    }

    #[test]
    fn passphrase_is_kept_as_typed() {
        let form = SetupForm {
            passphrase: " pw ".into(),
            ..form_with_server("ws://h/ws")
        };
        assert_eq!(
            form.validate(|_| true).unwrap().passphrase.as_deref(),
            Some(" pw ")
        );
        let form = form_with_server("ws://h/ws");
        assert_eq!(form.validate(|_| true).unwrap().passphrase, None);
    }

    #[test]
    fn clock_text_boundaries() {
        let rows = [
            (0, "0:00"),
            (59_999, "0:59"),
            (60_000, "1:00"),
            (3_599_999, "59:59"),
            (3_600_000, "1:00:00"),
            (5_400_000, "1:30:00"),
        ];
        for (ms, want) in rows {
            assert_eq!(clock_text(Millis(ms)), want, "{ms} ms");
        }
    }

    #[test]
    fn room_screen_flags_and_rows() {
        let screen = RoomScreen::new(&view(false, true), true, Some(Millis(1_000)), true, None);
        assert_eq!(screen.code, "K7Q2XM");
        assert_eq!(
            screen.members,
            vec![
                MemberRow {
                    name: "Ana".into(),
                    host: true,
                    me: false,
                    connected: false
                },
                MemberRow {
                    name: "Bo".into(),
                    host: false,
                    me: true,
                    connected: true
                },
            ]
        );
        assert_eq!(
            screen.chat,
            vec![ChatLine {
                name: "Ana".into(),
                text: "hi".into()
            }]
        );
        assert!(screen.online);
        assert!(!screen.playing);
        assert_eq!(screen.position, Some(Millis(1_000)));
        assert_eq!(screen.duration, Some(Millis(5_400_000)));
        assert_eq!(screen.title.as_deref(), Some("Film"));
        assert!(!screen.mismatch);
    }

    #[test]
    fn room_screen_playing() {
        assert!(RoomScreen::new(&view(true, true), true, None, true, None).playing);
    }

    #[test]
    fn mismatch_needs_an_active_item() {
        assert!(RoomScreen::new(&view(false, true), true, None, false, None).mismatch);
        let none = RoomScreen::new(&view(false, false), true, None, false, Some("x".into()));
        assert!(!none.mismatch);
        assert!(!none.playing);
        assert_eq!(none.title, None);
        assert_eq!(none.duration, None);
        assert_eq!(none.status.as_deref(), Some("x"));
    }

    #[test]
    fn notice_texts() {
        let bo = member(2, "Bo");
        let film = MediaFingerprint::parse("film").unwrap();
        let chat = ChatMessage {
            seq: ChatSeq(1),
            author: MemberId(2),
            author_name: bo.name.clone(),
            text: ChatText::parse("hi").unwrap(),
            sent_at: ServerInstant(0),
        };
        let rows = [
            (
                Notice::Rejected(Rejection {
                    reason: RejectReason::Internal,
                    message: "no".into(),
                }),
                Some("The server refused: no"),
            ),
            (
                Notice::MediaMismatch { active: film },
                Some("The room switched to a different file; your player is held paused"),
            ),
            (Notice::Chat(chat), None),
            (
                Notice::ConnectionLost,
                Some("Connection lost; reconnecting\u{2026} (paused)"),
            ),
            (Notice::Rejoined, Some("Reconnected")),
            (
                Notice::NotConnected,
                Some("Not connected; that wasn't sent"),
            ),
            (
                Notice::MemberDropped { member: bo.clone() },
                Some("Bo lost their connection"),
            ),
            (Notice::MemberBack { member: bo }, Some("Bo is back")),
        ];
        for (notice, want) in rows {
            assert_eq!(notice_text(&notice).as_deref(), want, "{notice:?}");
        }
    }
}
