//! The Cowatcher client window (egui/eframe): a driving adapter. The window
//! sends [`UiAction`]s over a channel; the session side publishes a
//! [`Screen`] snapshot through a [`UiHandle`]. The model is pure and tested;
//! rendering is checked by hand. Its look is `theme`, `icon`, and
//! `widgets`, per `docs/ui-styleguide.md`; `examples/styleguide.rs` draws
//! them all.

mod app;
mod handle;
pub mod icon;
mod model;
pub mod theme;
pub mod widgets;

#[cfg(all(test, target_os = "linux"))]
mod snapshot_tests;

pub use handle::UiHandle;
pub use model::{
    ChatLine, EMOJI_SUGGESTIONS, EmojiMatch, FREQUENT_EMOJI, MemberRow, RoomLog, RoomScreen,
    Screen, SetupField, SetupForm, SetupProblem, Start, StartFailure, SystemKind, SystemRow,
    TimelineEntry, Toast, ToastKind, UiAction, avatar_slot, chars_left, clock_text,
    complete_shortcode, emoji_suggestions, frequent_emoji, progress_permille, server_host,
    timeline,
};

use app::App;
use eframe::egui;
use tokio::sync::mpsc::UnboundedSender;

/// Opens the window and runs it on this (the main) thread until it is closed.
/// `form` is what the setup screen starts with; `connection_open` is whether
/// the setup screen's Connection section starts open (there are no saved
/// settings).
///
/// # Errors
///
/// The window or its renderer could not start or failed.
pub fn run(
    handle: UiHandle,
    actions: UnboundedSender<UiAction>,
    form: SetupForm,
    connection_open: bool,
) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cowatcher")
            .with_inner_size(theme::WINDOW_SIZE)
            .with_min_inner_size(theme::WINDOW_MIN_SIZE)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native_ext(
        "Cowatcher",
        options,
        Some(handle.context()),
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(App::new(handle, actions, form, connection_open)))
        }),
    )
}
