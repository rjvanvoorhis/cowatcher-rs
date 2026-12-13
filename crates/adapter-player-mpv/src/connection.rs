//! The socket task: owns the IPC stream and the mpv child process.

use crate::QUIT_TIMEOUT;
use crate::ipc::{self, Incoming, MpvEvent, PAUSE_OBSERVER, Reply};
use crate::tracker::{Action, Tracker};
use app::client::ports::PlayerError;
use domain::echo::PlayerEvent;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, WriteHalf};
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

pub(crate) enum Command {
    /// Send `command`; answer with mpv's reply.
    Request {
        command: Vec<Value>,
        reply: oneshot::Sender<Reply>,
    },
    /// `loadfile`; answered on `file-loaded`, or on the load's failure.
    Load {
        file: String,
        reply: oneshot::Sender<Result<(), PlayerError>>,
    },
}

enum Waiter {
    Caller(oneshot::Sender<Reply>),
    /// The pause observer: an error is logged, nothing else.
    Observe,
    /// `loadfile`'s own reply: an error fails `loading`.
    LoadFile,
    /// `time-pos` after a seek.
    Landing {
        generation: u64,
    },
}

type Loading = (String, oneshot::Sender<Result<(), PlayerError>>);

struct Connection<W> {
    writer: W,
    /// Starts at 1 (0 is mpv's "no id").
    next_id: u64,
    waiters: HashMap<u64, Waiter>,
    loading: Option<Loading>,
    tracker: Tracker,
    events: mpsc::Sender<PlayerEvent>,
}

enum Ended {
    PlayerDropped,
    MpvGone,
}

impl<W: AsyncWrite + Unpin> Connection<W> {
    async fn send(&mut self, command: &[Value], waiter: Waiter) -> io::Result<()> {
        let id = self.next_id;
        self.next_id += 1;
        self.waiters.insert(id, waiter);
        self.writer
            .write_all(ipc::encode(id, command).as_bytes())
            .await
    }

    fn emit(&self, event: PlayerEvent) {
        if let Err(mpsc::error::TrySendError::Full(e)) = self.events.try_send(event) {
            tracing::warn!(?e, "player event dropped: event buffer full");
        }
    }

    async fn on_line(&mut self, line: &str) -> io::Result<()> {
        let incoming = match ipc::parse(line) {
            Ok(incoming) => incoming,
            Err(e) => {
                tracing::warn!(%e, line, "ignoring an unparseable line from mpv");
                return Ok(());
            }
        };
        match incoming {
            Incoming::Reply { request_id, result } => self.on_reply(request_id, result),
            Incoming::Event(event) => self.on_event(event).await?,
        }
        Ok(())
    }

    fn on_reply(&mut self, request_id: u64, result: Reply) {
        let Some(waiter) = self.waiters.remove(&request_id) else {
            tracing::warn!(request_id, "reply to an unknown request id");
            return;
        };
        match waiter {
            Waiter::Caller(tx) => {
                let _ = tx.send(result);
            }
            Waiter::Observe => {
                if let Err(e) = result {
                    tracing::error!(%e, "mpv refused to observe pause");
                }
            }
            Waiter::LoadFile => {
                if let Err(e) = result
                    && let Some((file, tx)) = self.loading.take()
                {
                    let _ = tx.send(Err(PlayerError::Failed(format!("cannot open {file}: {e}"))));
                }
            }
            Waiter::Landing { generation } => {
                if let Ok(value) = result
                    && let Some(to) = ipc::seconds_to_millis(&value)
                    && let Some(event) = self.tracker.landed(generation, to)
                {
                    self.emit(event);
                }
            }
        }
    }

    async fn on_event(&mut self, event: MpvEvent) -> io::Result<()> {
        match &event {
            MpvEvent::FileLoaded => {
                if let Some((_, tx)) = self.loading.take() {
                    let _ = tx.send(Ok(()));
                }
            }
            MpvEvent::EndFile { reason, file_error } if reason == "error" => {
                if let Some((file, tx)) = self.loading.take() {
                    let why = file_error.as_deref().unwrap_or("loading failed");
                    let _ = tx.send(Err(PlayerError::Failed(format!(
                        "cannot open {file}: {why}"
                    ))));
                } else {
                    tracing::warn!(?file_error, "mpv failed to play a file nobody is loading");
                }
            }
            _ => {}
        }
        match self.tracker.on_event(&event) {
            Action::None => {}
            Action::Emit(e) => self.emit(e),
            Action::QueryLanding { generation } => {
                self.send(
                    &[json!("get_property"), json!("time-pos")],
                    Waiter::Landing { generation },
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn on_command(&mut self, command: Command) -> io::Result<()> {
        match command {
            Command::Request { command, reply } => self.send(&command, Waiter::Caller(reply)).await,
            Command::Load { file, reply } => {
                if self.loading.is_some() {
                    let _ = reply.send(Err(PlayerError::Failed(
                        "a load is already in progress".to_owned(),
                    )));
                    return Ok(());
                }
                let command = [json!("loadfile"), json!(file)];
                self.loading = Some((file, reply));
                self.send(&command, Waiter::LoadFile).await
            }
        }
    }
}

pub(crate) async fn run<S>(
    stream: S,
    mut child: tokio::process::Child,
    socket_path: PathBuf,
    mut commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<PlayerEvent>,
) where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (read, writer): (_, WriteHalf<S>) = tokio::io::split(stream);
    let mut lines = BufReader::new(read).lines();
    let mut conn = Connection {
        writer,
        next_id: 1,
        waiters: HashMap::new(),
        loading: None,
        tracker: Tracker::default(),
        events,
    };

    let observe = [
        json!("observe_property"),
        json!(PAUSE_OBSERVER),
        json!("pause"),
    ];
    let ended = if conn.send(&observe, Waiter::Observe).await.is_err() {
        Ended::MpvGone
    } else {
        loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(line)) => if conn.on_line(&line).await.is_err() { break Ended::MpvGone },
                    // EOF: mpv exited or closed the socket.
                    Ok(None) | Err(_) => break Ended::MpvGone,
                },
                command = commands.recv() => match command {
                    Some(command) => if conn.on_command(command).await.is_err() { break Ended::MpvGone },
                    None => break Ended::PlayerDropped,
                },
            }
        }
    };

    // The dropped senders make every pending and future call fail with `Exited`.
    drop(commands);
    conn.waiters.clear();
    conn.loading = None;
    if matches!(ended, Ended::PlayerDropped) {
        let id = conn.next_id;
        let _ = conn
            .writer
            .write_all(ipc::encode(id, &[json!("quit")]).as_bytes())
            .await;
    }
    if timeout(QUIT_TIMEOUT, child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    // mpv leaves the socket file behind.
    let _ = tokio::fs::remove_file(&socket_path).await;
    // Last: the events sender, so once the receiver ends, mpv is reaped and the socket is gone.
    drop(conn);
}
