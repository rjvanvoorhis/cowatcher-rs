//! The window's shared state: what the session side publishes and the window reads.

use crate::model::Screen;
use eframe::egui;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Shared between the window and the session side. Cheap to clone.
#[derive(Clone)]
pub struct UiHandle {
    ctx: egui::Context,
    screen: Arc<Mutex<Screen>>,
}

impl UiHandle {
    /// A handle showing the default (setup) screen.
    #[must_use]
    pub fn new() -> Self {
        UiHandle {
            ctx: egui::Context::default(),
            screen: Arc::new(Mutex::new(Screen::default())),
        }
    }

    /// Replaces the screen and wakes the window to redraw.
    pub fn show(&self, screen: Screen) {
        *lock(&self.screen) = screen;
        self.ctx.request_repaint();
    }

    /// A copy of the current screen.
    pub(crate) fn screen(&self) -> Screen {
        lock(&self.screen).clone()
    }

    pub(crate) fn context(&self) -> egui::Context {
        self.ctx.clone()
    }
}

impl Default for UiHandle {
    fn default() -> Self {
        Self::new()
    }
}
