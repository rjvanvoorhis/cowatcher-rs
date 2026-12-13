//! The window's pure model: the setup form and its validation, the screens
//! the window shows, and the text helpers. No egui types here, so all of it is
//! tested without a window.

use app::client::session::{ClientInput, Notice};
use domain::chat::{ChatSeq, ChatText};
use domain::ids::{MemberId, RoomCode, RoomCodeError};
use domain::media::MediaItem;
use domain::member::{DisplayName, Member, MemberError};
use domain::playback::Phase;
use domain::time::{Millis, ServerInstant};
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
    /// System rows (joins, drops, ...), oldest first.
    pub rows: Vec<SystemRow>,
    /// Transient messages, oldest first.
    pub toasts: Vec<Toast>,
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
    pub seq: ChatSeq,
    pub author: MemberId,
    pub name: String,
    pub text: String,
    pub sent_at: ServerInstant,
}

/// Something that happened in the room, shown inline in the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemRow {
    /// The newest chat message when it happened; `None` = before all chat.
    pub after: Option<ChatSeq>,
    pub kind: SystemKind,
}

/// What a system row says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemKind {
    Joined(String),
    Left(String),
    Dropped(String),
    Back(String),
    /// This client's connection came back.
    Rejoined,
}

impl SystemKind {
    /// The row's text (style guide §6).
    ///
    /// # Examples
    ///
    /// ```
    /// use adapter_ui_egui::SystemKind;
    ///
    /// assert_eq!(SystemKind::Joined("Ana".into()).text(), "Ana joined");
    /// assert_eq!(SystemKind::Left("Ana".into()).text(), "Ana left");
    /// assert_eq!(SystemKind::Dropped("Ana".into()).text(), "Ana lost connection");
    /// assert_eq!(SystemKind::Back("Ana".into()).text(), "Ana is back");
    /// assert_eq!(SystemKind::Rejoined.text(), "You're back");
    /// ```
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            SystemKind::Joined(name) => format!("{name} joined"),
            SystemKind::Left(name) => format!("{name} left"),
            SystemKind::Dropped(name) => format!("{name} lost connection"),
            SystemKind::Back(name) => format!("{name} is back"),
            SystemKind::Rejoined => "You're back".to_owned(),
        }
    }
}

/// A transient message, shown floating above the composer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
}

/// What a toast says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToastKind {
    Rejected(String),
    NotConnected,
}

impl ToastKind {
    /// The toast's text (style guide §6).
    ///
    /// # Examples
    ///
    /// ```
    /// use adapter_ui_egui::ToastKind;
    ///
    /// assert_eq!(
    ///     ToastKind::Rejected("not the host".into()).text(),
    ///     "The server refused: not the host"
    /// );
    /// assert_eq!(ToastKind::NotConnected.text(), "Not connected; that wasn't sent");
    /// ```
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            ToastKind::Rejected(reason) => format!("The server refused: {reason}"),
            ToastKind::NotConnected => "Not connected; that wasn't sent".to_owned(),
        }
    }
}

/// The most system rows kept.
const MAX_ROWS: usize = 500;
/// The most toasts kept.
const MAX_TOASTS: usize = 10;

/// The window's record of what happened in the room, built up from notices.
#[derive(Debug, Clone, Default)]
pub struct RoomLog {
    rows: Vec<SystemRow>,
    toasts: Vec<Toast>,
    next_toast: u64,
    members: Vec<Member>,
}

impl RoomLog {
    /// Starts from the room as it is: no rows for the members already there.
    #[must_use]
    pub fn new(view: &RoomView) -> Self {
        RoomLog {
            members: view.members().to_vec(),
            ..RoomLog::default()
        }
    }

    /// Records `notice` (if any), then the members who joined or left since
    /// the last call.
    pub fn record(&mut self, notice: Option<&Notice>, view: &RoomView) {
        let anchor = view.chat().last().map(|message| message.seq);
        let row = |log: &mut RoomLog, kind| {
            log.rows.push(SystemRow {
                after: anchor,
                kind,
            });
        };
        match notice {
            Some(Notice::MemberDropped { member }) => {
                row(self, SystemKind::Dropped(member.name.to_string()));
            }
            Some(Notice::MemberBack { member }) => {
                row(self, SystemKind::Back(member.name.to_string()));
            }
            Some(Notice::Rejoined) => row(self, SystemKind::Rejoined),
            Some(Notice::Rejected(rejection)) => {
                self.push_toast(ToastKind::Rejected(rejection.message.clone()));
            }
            Some(Notice::NotConnected) => self.push_toast(ToastKind::NotConnected),
            _ => {}
        }
        let now = view.members();
        for member in now {
            if !self.members.iter().any(|old| old.id == member.id) {
                row(self, SystemKind::Joined(member.name.to_string()));
            }
        }
        let gone: Vec<String> = self
            .members
            .iter()
            .filter(|old| !now.iter().any(|member| member.id == old.id))
            .map(|old| old.name.to_string())
            .collect();
        for name in gone {
            row(self, SystemKind::Left(name));
        }
        self.members = now.to_vec();
        if self.rows.len() > MAX_ROWS {
            let excess = self.rows.len() - MAX_ROWS;
            self.rows.drain(..excess);
        }
    }

    fn push_toast(&mut self, kind: ToastKind) {
        self.toasts.push(Toast {
            id: self.next_toast,
            kind,
        });
        self.next_toast += 1;
        if self.toasts.len() > MAX_TOASTS {
            let excess = self.toasts.len() - MAX_TOASTS;
            self.toasts.drain(..excess);
        }
    }

    /// The system rows, oldest first.
    #[must_use]
    pub fn rows(&self) -> &[SystemRow] {
        &self.rows
    }

    /// The toasts, oldest first.
    #[must_use]
    pub fn toasts(&self) -> &[Toast] {
        &self.toasts
    }
}

/// Consecutive messages within this gap by one author share a header.
pub const GROUP_GAP: Millis = Millis(300_000);

/// One entry of the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimelineEntry<'a> {
    /// One author's consecutive messages.
    Group { name: &'a str, lines: Vec<&'a str> },
    /// Something that happened.
    System(&'a SystemRow),
}

/// Chat and system rows in arrival order, with messages grouped.
///
/// A row goes after the last message whose `seq` is at most the row's
/// `after`; a row anchored before all chat goes first. A system row always
/// breaks a group.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::{SystemKind, SystemRow, TimelineEntry, timeline};
///
/// let rows = [SystemRow { after: None, kind: SystemKind::Rejoined }];
/// assert_eq!(timeline(&[], &rows), vec![TimelineEntry::System(&rows[0])]);
/// ```
#[must_use]
pub fn timeline<'a>(chat: &'a [ChatLine], rows: &'a [SystemRow]) -> Vec<TimelineEntry<'a>> {
    let mut entries: Vec<TimelineEntry<'a>> = Vec::new();
    let mut pending = rows.iter().peekable();
    let mut previous: Option<&ChatLine> = None;
    let mut system_since_previous = false;
    let mut push_rows =
        |entries: &mut Vec<TimelineEntry<'a>>, upto: Option<ChatSeq>, all: bool| -> bool {
            let mut any = false;
            while let Some(row) = pending.peek() {
                let due = all || row.after.is_none_or(|after| Some(after) < upto);
                if !due {
                    break;
                }
                entries.push(TimelineEntry::System(row));
                pending.next();
                any = true;
            }
            any
        };
    for line in chat {
        // Rows anchored before this message (after < line.seq) come first.
        if push_rows(&mut entries, Some(line.seq), false) {
            system_since_previous = true;
        }
        let joins = !system_since_previous
            && previous.is_some_and(|prev| {
                prev.author == line.author
                    && line.sent_at.saturating_since(prev.sent_at) <= GROUP_GAP
            });
        match entries.last_mut() {
            Some(TimelineEntry::Group { lines, .. }) if joins => lines.push(&line.text),
            _ => entries.push(TimelineEntry::Group {
                name: &line.name,
                lines: vec![&line.text],
            }),
        }
        previous = Some(line);
        system_since_previous = false;
    }
    push_rows(&mut entries, None, true);
    entries
}

/// How far through `duration` the `position` is, in thousandths, at most 1000;
/// 0 when `duration` is 0.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::progress_permille;
/// use domain::time::Millis;
///
/// assert_eq!(progress_permille(Millis(0), Millis(100)), 0);
/// assert_eq!(progress_permille(Millis(50), Millis(100)), 500);
/// assert_eq!(progress_permille(Millis(1), Millis(3)), 333);
/// assert_eq!(progress_permille(Millis(150), Millis(100)), 1000);
/// assert_eq!(progress_permille(Millis(5), Millis(0)), 0);
/// ```
#[must_use]
pub fn progress_permille(position: Millis, duration: Millis) -> u16 {
    if duration.0 == 0 {
        return 0;
    }
    let permille = u128::from(position.0) * 1000 / u128::from(duration.0);
    u16::try_from(permille.min(1000)).unwrap_or(1000)
}

/// The draft length past which the composer counts down.
const COUNTDOWN_FROM: usize = 1_800;

/// How many characters the draft may still grow by, once it is long enough to
/// matter (more than 1 800 characters); `None` before that.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::chars_left;
///
/// assert_eq!(chars_left(&"a".repeat(1_800)), None);
/// assert_eq!(chars_left(&"a".repeat(1_801)), Some(199));
/// assert_eq!(chars_left(&"a".repeat(2_000)), Some(0));
/// assert_eq!(chars_left(&"a".repeat(2_005)), Some(0));
/// ```
#[must_use]
pub fn chars_left(draft: &str) -> Option<usize> {
    let n = draft.chars().count();
    (n > COUNTDOWN_FROM).then(|| ChatText::MAX_CHARS.saturating_sub(n))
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
        log: &RoomLog,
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
                seq: message.seq,
                author: message.author,
                name: message.author_name.to_string(),
                text: message.text.as_str().to_owned(),
                sent_at: message.sent_at,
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
            rows: log.rows().to_vec(),
            toasts: log.toasts().to_vec(),
        }
    }
}

/// The most suggestions the `:` popup shows.
pub const EMOJI_SUGGESTIONS: usize = 8;

/// The picker grid's emoji, as shortcodes, in grid order (3 rows of 8).
pub const FREQUENT_EMOJI: [&str; 24] = [
    "joy",
    "rofl",
    "heart_eyes",
    "smile",
    "wink",
    "thinking",
    "sob",
    "scream",
    "+1",
    "-1",
    "clap",
    "pray",
    "wave",
    "eyes",
    "fire",
    "100",
    "heart",
    "tada",
    "popcorn",
    "skull",
    "sweat_smile",
    "grimacing",
    "sleeping",
    "partying_face",
];

/// One suggestion in the `:` popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmojiMatch {
    pub emoji: &'static str,
    pub shortcode: &'static str,
}

/// Whether `c` may appear in a shortcode.
fn is_shortcode_char(c: char) -> bool {
    matches!(c, 'a'..='z' | '0'..='9' | '_' | '+' | '-')
}

/// Suggestions for the word at the cursor: `:` then at least two shortcode
/// characters (`a-z 0-9 _ + -`, case ignored). Exact shortcodes first, then
/// prefixes, then substrings, each in `emojis::iter()` order; one entry per
/// emoji (its first matching shortcode); at most [`EMOJI_SUGGESTIONS`].
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::emoji_suggestions;
///
/// let sm = emoji_suggestions(":sm");
/// assert_eq!((sm[0].emoji, sm[0].shortcode), ("\u{1F603}", "smiley"));
/// assert_eq!((sm[1].emoji, sm[1].shortcode), ("\u{1F604}", "smile"));
/// assert_eq!(emoji_suggestions(":fire")[0].emoji, "\u{1F525}");
/// assert_eq!(emoji_suggestions(":+1")[0].emoji, "\u{1F44D}");
/// assert!(emoji_suggestions(":heart").len() <= 8);
/// // Too short, no colon, a closing colon, or no match.
/// assert!(emoji_suggestions(":s").is_empty());
/// assert!(emoji_suggestions("sm").is_empty());
/// assert!(emoji_suggestions(":smile:").is_empty());
/// assert!(emoji_suggestions(":zzzzq").is_empty());
/// ```
#[must_use]
pub fn emoji_suggestions(word: &str) -> Vec<EmojiMatch> {
    let Some(query) = word.strip_prefix(':') else {
        return Vec::new();
    };
    let query = query.to_lowercase();
    if query.chars().count() < 2 || !query.chars().all(is_shortcode_char) {
        return Vec::new();
    }
    let matchers: [fn(&str, &str) -> bool; 3] = [
        |code, q| code == q,
        |code, q| code.starts_with(q),
        |code, q| code.contains(q),
    ];
    let mut found: Vec<EmojiMatch> = Vec::new();
    for matches in matchers {
        for emoji in emojis::iter() {
            if found.len() == EMOJI_SUGGESTIONS {
                return found;
            }
            if found.iter().any(|m| m.emoji == emoji.as_str()) {
                continue;
            }
            if let Some(shortcode) = emoji.shortcodes().find(|code| matches(code, &query)) {
                found.push(EmojiMatch {
                    emoji: emoji.as_str(),
                    shortcode,
                });
            }
        }
    }
    found
}

/// Turns a complete `:shortcode:` that ends at `cursor` (a char index) into
/// its emoji. The opening `:` must be at the start or after whitespace, and
/// the shortcode must exist. Returns the new text and cursor.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::complete_shortcode;
///
/// assert_eq!(complete_shortcode("hi :smile:", 10), Some(("hi \u{1F604}".to_owned(), 4)));
/// assert_eq!(complete_shortcode(":fire:", 6), Some(("\u{1F525}".to_owned(), 1)));
/// assert_eq!(complete_shortcode("x :smile: y", 9), Some(("x \u{1F604} y".to_owned(), 3)));
/// assert_eq!(complete_shortcode("a:smile:", 8), None);
/// assert_eq!(complete_shortcode(":nope:", 6), None);
/// assert_eq!(complete_shortcode(":smile", 6), None);
/// ```
#[must_use]
pub fn complete_shortcode(text: &str, cursor: usize) -> Option<(String, usize)> {
    let chars: Vec<char> = text.chars().collect();
    let before = chars.get(..cursor)?;
    let (&':', rest) = before.split_last()? else {
        return None;
    };
    let open = rest.iter().rposition(|&c| c == ':')?;
    let code: String = rest.get(open + 1..)?.iter().collect();
    if code.is_empty() || !code.chars().all(is_shortcode_char) {
        return None;
    }
    if open > 0 && !chars.get(open - 1)?.is_whitespace() {
        return None;
    }
    let emoji = emojis::get_by_shortcode(&code)?.as_str();
    let mut result: String = chars[..open].iter().collect();
    result.push_str(emoji);
    result.extend(chars.get(cursor..)?);
    Some((result, open + emoji.chars().count()))
}

/// The emoji for each of [`FREQUENT_EMOJI`], in order.
///
/// # Examples
///
/// ```
/// use adapter_ui_egui::frequent_emoji;
///
/// assert_eq!(frequent_emoji().len(), 24);
/// ```
#[must_use]
pub fn frequent_emoji() -> Vec<&'static str> {
    FREQUENT_EMOJI
        .into_iter()
        .filter_map(emojis::get_by_shortcode)
        .map(emojis::Emoji::as_str)
        .collect()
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
        let v = view(false, true);
        let screen = RoomScreen::new(&v, true, Some(Millis(1_000)), true, &RoomLog::new(&v));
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
                seq: ChatSeq(1),
                author: MemberId(1),
                name: "Ana".into(),
                text: "hi".into(),
                sent_at: ServerInstant(5),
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
        let v = view(true, true);
        assert!(RoomScreen::new(&v, true, None, true, &RoomLog::new(&v)).playing);
    }

    #[test]
    fn mismatch_needs_an_active_item() {
        let v = view(false, true);
        assert!(RoomScreen::new(&v, true, None, false, &RoomLog::new(&v)).mismatch);
        let v = view(false, false);
        let none = RoomScreen::new(&v, true, None, false, &RoomLog::new(&v));
        assert!(!none.mismatch);
        assert!(!none.playing);
        assert_eq!(none.title, None);
        assert_eq!(none.duration, None);
    }

    fn line(seq: u64, author: u64, at: u64) -> ChatLine {
        ChatLine {
            seq: ChatSeq(seq),
            author: MemberId(author),
            name: format!("m{author}"),
            text: format!("t{seq}"),
            sent_at: ServerInstant(at),
        }
    }

    fn row(after: Option<u64>) -> SystemRow {
        SystemRow {
            after: after.map(ChatSeq),
            kind: SystemKind::Rejoined,
        }
    }

    /// A compact shape: `G(t1,t2)` for a group, `S` for a system row.
    fn shape(entries: &[TimelineEntry<'_>]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| match entry {
                TimelineEntry::Group { lines, .. } => format!("G({})", lines.join(",")),
                TimelineEntry::System(_) => "S".to_owned(),
            })
            .collect()
    }

    #[test]
    fn timeline_grouping_and_placement() {
        let rows: [(Vec<ChatLine>, Vec<SystemRow>, Vec<&str>); 6] = [
            (
                vec![line(1, 1, 0), line(2, 1, 299_999)],
                vec![],
                vec!["G(t1,t2)"],
            ),
            (
                vec![line(1, 1, 0), line(2, 1, 300_000)],
                vec![],
                vec!["G(t1,t2)"],
            ),
            (
                vec![line(1, 1, 0), line(2, 1, 300_001)],
                vec![],
                vec!["G(t1)", "G(t2)"],
            ),
            (
                vec![line(1, 1, 0), line(2, 2, 1)],
                vec![],
                vec!["G(t1)", "G(t2)"],
            ),
            (
                vec![line(1, 1, 0), line(2, 1, 1)],
                vec![row(Some(1))],
                vec!["G(t1)", "S", "G(t2)"],
            ),
            (
                vec![line(1, 1, 0), line(2, 1, 1)],
                vec![row(None)],
                vec!["S", "G(t1,t2)"],
            ),
        ];
        for (chat, system, want) in rows {
            assert_eq!(shape(&timeline(&chat, &system)), want);
        }
    }

    #[test]
    fn timeline_puts_trailing_rows_last() {
        let chat = [line(1, 1, 0)];
        let system = [row(Some(1)), row(Some(1))];
        assert_eq!(shape(&timeline(&chat, &system)), vec!["G(t1)", "S", "S"]);
    }

    #[test]
    fn room_log_seeds_without_rows() {
        let v = view(false, true);
        let log = RoomLog::new(&v);
        assert_eq!(log.rows().len(), 0);
        assert_eq!(log.toasts().len(), 0);
    }

    #[test]
    fn a_drop_is_anchored_to_the_last_message() {
        let v = view(false, true);
        let mut log = RoomLog::new(&v);
        log.record(
            Some(&Notice::MemberDropped {
                member: member(1, "Ana"),
            }),
            &v,
        );
        assert_eq!(
            log.rows(),
            [SystemRow {
                after: Some(ChatSeq(1)),
                kind: SystemKind::Dropped("Ana".into())
            }]
        );
    }

    #[test]
    fn toasts_count_up_from_zero() {
        let v = view(false, true);
        let mut log = RoomLog::new(&v);
        let rejected = Notice::Rejected(Rejection {
            reason: RejectReason::Internal,
            message: "no".into(),
        });
        log.record(Some(&rejected), &v);
        log.record(Some(&Notice::NotConnected), &v);
        assert_eq!(
            log.toasts(),
            [
                Toast {
                    id: 0,
                    kind: ToastKind::Rejected("no".into())
                },
                Toast {
                    id: 1,
                    kind: ToastKind::NotConnected
                },
            ]
        );
    }

    #[test]
    fn joins_and_leaves_come_from_the_member_list() {
        let v = view(false, true);
        let mut log = RoomLog::new(&v);
        let mut parts = RoomViewParts {
            code: v.code().clone(),
            me: MemberId(2),
            host: MemberId(1),
            revision: Revision(1),
            members: vec![member(1, "Ana"), member(2, "Bo"), member(3, "Cy")],
            disconnected: vec![],
            media: vec![],
            active: None,
            chat: vec![],
        };
        let bigger = RoomView::new(parts.clone()).unwrap();
        log.record(None, &bigger);
        assert_eq!(
            log.rows().last().map(|r| &r.kind),
            Some(&SystemKind::Joined("Cy".into()))
        );
        parts.members = vec![member(1, "Ana"), member(2, "Bo")];
        log.record(None, &RoomView::new(parts).unwrap());
        assert_eq!(
            log.rows().last().map(|r| &r.kind),
            Some(&SystemKind::Left("Cy".into()))
        );
        assert_eq!(log.rows().len(), 2);
    }

    #[test]
    fn the_501st_row_drops_the_first() {
        let v = view(false, true);
        let mut log = RoomLog::new(&v);
        for i in 0..=MAX_ROWS {
            let name = format!("m{i}");
            log.record(
                Some(&Notice::MemberBack {
                    member: member(9, &name),
                }),
                &v,
            );
        }
        assert_eq!(log.rows().len(), MAX_ROWS);
        assert_eq!(log.rows()[0].kind, SystemKind::Back("m1".into()));
    }
}
