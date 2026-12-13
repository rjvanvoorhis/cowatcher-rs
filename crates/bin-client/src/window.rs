//! The window's session controller: turns the window's [`UiAction`]s into
//! sessions (one after another) and publishes what the room looks like back
//! to the window.

use crate::event_loop::{self, Ending};
use crate::start::{
    DEFAULT_PASSPHRASE, DEFAULT_SERVER, Mode, Running, start, title_for, wait_for_player_exit,
};
use adapter_player_mpv::MpvConfig;
use adapter_ui_egui::{RoomScreen, Screen, Start, UiAction, UiHandle, notice_text};
use app::client::session::{CreateRequest, JoinRequest};
use std::time::Duration;
use tokio::sync::mpsc;

/// How often the loop ticks (pings and drift correction); the session wants about 1 s.
const TICK: Duration = Duration::from_secs(1);

/// How many window inputs may wait for the loop.
const INPUT_BUFFER: usize = 16;

/// The room request for a start: join with the code, or create titled by the file's name.
fn mode_for(start: Start) -> anyhow::Result<Mode> {
    let Start { name, join, file } = start;
    match join {
        Some(code) => Ok(Mode::Join(JoinRequest { code, name, file })),
        None => Ok(Mode::Create(CreateRequest {
            name,
            title: title_for(&file)?,
            file,
        })),
    }
}

/// Shows why a start failed on the setup screen.
fn show_setup_error(ui: &UiHandle, error: &anyhow::Error) {
    tracing::warn!("could not start: {error:#}");
    ui.show(Screen::Setup {
        error: Some(format!("{error:#}")),
    });
}

/// Drives sessions for the window until it closes (the action channel ends).
pub async fn control(mut actions: mpsc::UnboundedReceiver<UiAction>, ui: UiHandle, mpv: MpvConfig) {
    loop {
        // 1. Wait for a start.
        let start_request = loop {
            match actions.recv().await {
                Some(UiAction::Start(start)) => break start,
                Some(_) => {}
                None => return,
            }
        };
        // 2. Build the mode.
        let mode = match mode_for(start_request) {
            Ok(mode) => mode,
            Err(e) => {
                show_setup_error(&ui, &e);
                continue;
            }
        };
        // 3. Start.
        let passphrase = DEFAULT_PASSPHRASE.filter(|p| !p.is_empty());
        let mut running = match start(DEFAULT_SERVER, passphrase, &mpv, mode).await {
            Ok(running) => running,
            Err(e) => {
                show_setup_error(&ui, &e);
                continue;
            }
        };
        // 4. Run the session.
        let mut status: Option<String> = None;
        let (inputs_tx, mut inputs_rx) = mpsc::channel(INPUT_BUFFER);
        let mut window_closed = false;
        ui.show(Screen::Room(RoomScreen::new(
            running.session.view(),
            running.session.is_online(),
            running.session.room_position(),
            running.session.active_is_local(),
            None,
        )));
        let outcome = event_loop::run(
            &mut running.session,
            &mut running.server_events,
            &mut running.player_events,
            &mut inputs_rx,
            TICK,
            async {
                loop {
                    match actions.recv().await {
                        Some(UiAction::Input(input)) => {
                            let _ = inputs_tx.send(input).await;
                        }
                        Some(UiAction::Leave) => return,
                        Some(UiAction::Start(_)) => {}
                        None => {
                            window_closed = true;
                            return;
                        }
                    }
                }
            },
            |session, notice| {
                if let Some(text) = notice.as_ref().and_then(notice_text) {
                    status = Some(text);
                }
                ui.show(Screen::Room(RoomScreen::new(
                    session.view(),
                    session.is_online(),
                    session.room_position(),
                    session.active_is_local(),
                    status.clone(),
                )));
            },
        )
        .await;
        // 5. End the session.
        let message = match outcome {
            Ok(Ending::PlayerClosed) => {
                tracing::info!("the player was closed; left the room");
                "The player was closed, so you left the room.".to_owned()
            }
            Ok(Ending::Interrupted) => {
                tracing::info!("left the room");
                "You left the room.".to_owned()
            }
            Err(e) => {
                tracing::warn!("the session ended: {e}");
                format!("The session ended: {e}")
            }
        };
        let Running {
            session,
            mut player_events,
            ..
        } = running;
        session.leave().await;
        wait_for_player_exit(&mut player_events).await;
        if window_closed {
            return;
        }
        ui.show(Screen::Ended { message });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use domain::ids::RoomCode;
    use domain::media::MediaTitle;
    use domain::member::DisplayName;
    use std::path::PathBuf;

    fn start(join: Option<&str>) -> Start {
        Start {
            name: DisplayName::parse("Ana").unwrap(),
            join: join.map(|code| RoomCode::parse(code).unwrap()),
            file: PathBuf::from("/m/My Film.mkv"),
        }
    }

    #[test]
    fn a_create_titles_the_room_by_the_file_stem() {
        let Mode::Create(request) = mode_for(start(None)).unwrap() else {
            panic!("expected Create");
        };
        assert_eq!(request.title, MediaTitle::parse("My Film").unwrap());
        assert_eq!(request.file, PathBuf::from("/m/My Film.mkv"));
    }

    #[test]
    fn a_join_keeps_the_code() {
        let Mode::Join(request) = mode_for(start(Some("k7q-2xm"))).unwrap() else {
            panic!("expected Join");
        };
        assert_eq!(request.code.as_str(), "K7Q2XM");
        assert_eq!(request.name.as_str(), "Ana");
    }
}
