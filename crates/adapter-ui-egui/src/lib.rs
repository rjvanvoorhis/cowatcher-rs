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

pub use handle::UiHandle;
pub use model::{
    ChatLine, MemberRow, RoomScreen, Screen, SetupForm, SetupProblem, Start, UiAction, avatar_slot,
    clock_text, notice_text,
};

use app::App;
use eframe::egui;
use tokio::sync::mpsc::UnboundedSender;

/// Opens the window and runs it on this (the main) thread until it is closed.
/// `form` is what the setup screen starts with.
///
/// # Errors
///
/// The window or its renderer could not start or failed.
pub fn run(
    handle: UiHandle,
    actions: UnboundedSender<UiAction>,
    form: SetupForm,
) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cowatcher")
            .with_inner_size([480.0, 640.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native_ext(
        "Cowatcher",
        options,
        Some(handle.context()),
        Box::new(move |_cc| Ok(Box::new(App::new(handle, actions, form)))),
    )
}
