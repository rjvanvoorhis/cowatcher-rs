//! Screenshot tests: each screen is drawn headlessly and compared with a
//! reference PNG in `tests/snapshots/`. Linux only (font rasterization differs
//! per platform). `UPDATE_SNAPSHOTS=1` regenerates the references.

use crate::app::App;
use crate::handle::UiHandle;
use crate::model::{
    ChatLine, MemberRow, RoomScreen, Screen, SetupForm, StartFailure, SystemKind, SystemRow, Toast,
    ToastKind,
};
use crate::theme;
use domain::chat::ChatSeq;
use domain::ids::MemberId;
use domain::time::{Millis, ServerInstant};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// Serializes the tests: lavapipe crashes (SIGSEGV) when several wgpu devices
/// are live at once under load, so one harness runs at a time.
static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes the GPU lock for the whole test. A failed test doesn't poison it.
fn gpu() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The window's setup-screen size.
const SETUP_SIZE: [f32; 2] = [480.0, 640.0];

/// A harness drawing the window at `size`, themed like `run` does.
fn harness(app: App, size: [f32; 2]) -> Harness<'static, App> {
    let mut harness = Harness::builder()
        .with_size(egui::vec2(size[0], size[1]))
        .wgpu()
        // The setup screen's text inputs have no accessible names yet.
        .with_accessibility_check(false)
        // The harness has no emoji font; they draw as boxes.
        .allow_missing_glyphs()
        .with_context_setup(theme::apply)
        .build_eframe(|_cc| app);
    harness.step();
    harness
}

/// Steps until the UI settles. Not for screens with a spinner.
fn settle(app: App, size: [f32; 2]) -> Harness<'static, App> {
    let mut h = harness(app, size);
    h.run();
    h
}

/// An `App` showing `screen`, with `form` in the setup fields.
fn app(screen: Screen, form: SetupForm, connection_open: bool) -> App {
    let handle = UiHandle::new();
    handle.show(screen);
    let (actions, _rx) = tokio::sync::mpsc::unbounded_channel();
    App::new(handle, actions, form, connection_open)
}

fn form() -> SetupForm {
    SetupForm {
        name: "Ana".into(),
        server: "wss://watch.example.ts.net/ws".into(),
        ..SetupForm::default()
    }
}

fn setup() -> Screen {
    Screen::Setup { failure: None }
}

#[test]
fn setup_create() {
    let _gpu = gpu();
    let mut h = settle(app(setup(), form(), false), SETUP_SIZE);
    h.snapshot("setup_create");
}

#[test]
fn setup_join_open() {
    let _gpu = gpu();
    let form = SetupForm {
        join: true,
        ..form()
    };
    let mut h = settle(app(setup(), form, true), SETUP_SIZE);
    h.snapshot("setup_join_open");
}

#[test]
fn setup_field_errors() {
    let _gpu = gpu();
    let form = SetupForm {
        join: true,
        ..SetupForm::default()
    };
    let mut h = settle(app(setup(), form, false), SETUP_SIZE);
    h.get_by_label("Join room").click();
    h.run();
    h.snapshot("setup_field_errors");
}

#[test]
fn setup_refused() {
    let _gpu = gpu();
    let screen = Screen::Setup {
        failure: Some(StartFailure {
            message: "The server refused: wrong passphrase".into(),
            connecting: true,
        }),
    };
    let mut h = settle(app(screen, form(), true), SETUP_SIZE);
    h.snapshot("setup_refused");
}

#[test]
fn setup_starting() {
    let _gpu = gpu();
    // The spinner repaints forever, so `run()` never settles: step a fixed
    // number of frames (the harness's frame time is fixed, so this is stable).
    let mut h = harness(app(Screen::Starting, form(), false), SETUP_SIZE);
    h.run_steps(5);
    h.snapshot("setup_starting");
}

#[test]
fn setup_ended() {
    let _gpu = gpu();
    let screen = Screen::Ended {
        message: "You left the room.".into(),
        failed: false,
    };
    let mut h = settle(app(screen, form(), false), SETUP_SIZE);
    h.snapshot("setup_ended");
}

/// The window's room-screen size.
const ROOM_SIZE: [f32; 2] = [1000.0, 640.0];
/// A narrow window: the member list hides behind a toggle.
const NARROW_SIZE: [f32; 2] = [800.0, 640.0];

fn chat_line(seq: u64, author: u64, name: &str, text: &str, sent_at: u64) -> ChatLine {
    ChatLine {
        seq: ChatSeq(seq),
        author: MemberId(author),
        name: name.into(),
        text: text.into(),
        sent_at: ServerInstant(sent_at),
    }
}

/// Ana (host) and Bo (you) in room K7Q2XM, watching "Film night" at 12:04.
fn room() -> RoomScreen {
    RoomScreen {
        code: "K7Q2XM".into(),
        members: vec![
            MemberRow {
                name: "Ana".into(),
                host: true,
                me: false,
                connected: true,
            },
            MemberRow {
                name: "Bo".into(),
                host: false,
                me: true,
                connected: true,
            },
        ],
        chat: vec![
            chat_line(1, 1, "Ana", "hi! ready?", 0),
            chat_line(2, 1, "Ana", "got my popcorn", 60_000),
            chat_line(3, 2, "Bo", "yes, press play", 120_000),
            chat_line(4, 1, "Ana", "back from the kitchen", 480_000),
        ],
        online: true,
        playing: false,
        position: Some(Millis(724_000)),
        duration: Some(Millis(5_400_000)),
        title: Some("Film night".into()),
        mismatch: false,
        rows: vec![SystemRow {
            after: Some(ChatSeq(2)),
            kind: SystemKind::Joined("Bo".into()),
        }],
        toasts: Vec::new(),
    }
}

fn room_harness(room: RoomScreen, size: [f32; 2]) -> Harness<'static, App> {
    settle(app(Screen::Room(room), SetupForm::default(), false), size)
}

#[test]
fn room_wide() {
    let _gpu = gpu();
    let mut h = room_harness(room(), ROOM_SIZE);
    h.snapshot("room_wide");
}

#[test]
fn room_narrow() {
    let _gpu = gpu();
    let mut h = room_harness(room(), NARROW_SIZE);
    h.snapshot("room_narrow");
}

#[test]
fn room_narrow_members() {
    let _gpu = gpu();
    let mut h = room_harness(room(), NARROW_SIZE);
    h.get_by_label("Show members").click();
    h.run();
    h.snapshot("room_narrow_members");
}

#[test]
fn room_offline() {
    let _gpu = gpu();
    let mut room = room();
    room.online = false;
    room.members[1].connected = false;
    // The user panel's spinner repaints forever, so step a fixed number of
    // frames instead of `run()`.
    let mut h = harness(
        app(Screen::Room(room), SetupForm::default(), false),
        ROOM_SIZE,
    );
    h.run_steps(5);
    h.snapshot("room_offline");
}

#[test]
fn room_mismatch() {
    let _gpu = gpu();
    let mut room = room();
    room.mismatch = true;
    let mut h = room_harness(room, ROOM_SIZE);
    h.snapshot("room_mismatch");
}

#[test]
fn room_empty() {
    let _gpu = gpu();
    let mut room = room();
    room.chat.clear();
    room.rows.clear();
    room.title = None;
    let mut h = room_harness(room, ROOM_SIZE);
    h.snapshot("room_empty");
}

#[test]
fn room_toasts() {
    let _gpu = gpu();
    let mut room = room();
    room.toasts = vec![
        Toast {
            id: 0,
            kind: ToastKind::Rejected("not the host".into()),
        },
        Toast {
            id: 1,
            kind: ToastKind::NotConnected,
        },
    ];
    let mut h = harness(
        app(Screen::Room(room), SetupForm::default(), false),
        ROOM_SIZE,
    );
    // Toasts schedule a repaint for their expiry, so step a fixed number of
    // frames instead of `run()`.
    h.run_steps(5);
    h.snapshot("room_toasts");
}

#[test]
fn room_emoji_popup() {
    let _gpu = gpu();
    let mut h = room_harness(room(), ROOM_SIZE);
    let composer = h.get_by_role(egui::accesskit::Role::TextInput);
    composer.focus();
    composer.type_text(":sm");
    h.run();
    h.snapshot("room_emoji_popup");
}

#[test]
fn room_emoji_picker() {
    let _gpu = gpu();
    let mut h = room_harness(room(), ROOM_SIZE);
    h.get_by_label("Insert an emoji").click();
    h.run();
    h.snapshot("room_emoji_picker");
}

#[test]
fn a_typed_shortcode_becomes_the_emoji() {
    let _gpu = gpu();
    let mut h = room_harness(room(), ROOM_SIZE);
    let composer = h.get_by_role(egui::accesskit::Role::TextInput);
    composer.focus();
    composer.type_text(":fire:");
    h.run();
    assert_eq!(h.state().draft, "\u{1F525}");
}

#[test]
fn room_markdown() {
    let _gpu = gpu();
    let mut room = room();
    room.chat[0].text = "**bold**, *italic*, `code`, ~~gone~~ and https://example.com".into();
    let mut h = room_harness(room, ROOM_SIZE);
    h.snapshot("room_markdown");
}
