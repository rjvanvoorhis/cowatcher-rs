//! The pure wire layer: mpv's JSON lines in and out, and unit conversion.

use domain::time::Millis;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The observer id of the `pause` property (observer ids are separate from request ids).
pub(crate) const PAUSE_OBSERVER: u64 = 1;

/// mpv's answer to a request: its `data` (`Null` if absent) on success, its `error` string otherwise.
pub(crate) type Reply = Result<Value, String>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Incoming {
    Reply { request_id: u64, result: Reply },
    Event(MpvEvent),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum MpvEvent {
    /// `property-change` for the `pause` observer, with boolean data.
    PauseChanged(bool),
    Seek,
    PlaybackRestart,
    StartFile,
    FileLoaded,
    /// `reason` is empty if absent.
    EndFile {
        reason: String,
        file_error: Option<String>,
    },
    /// Anything else (video-reconfig, idle, other properties, non-bool pause data).
    Other,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ParseError {
    #[error("not JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("neither an event nor a reply")]
    Unrecognized,
}

#[derive(Deserialize)]
struct Raw {
    event: Option<String>,
    request_id: Option<u64>,
    error: Option<String>,
    #[serde(default)]
    data: Value,
    id: Option<u64>,
    name: Option<String>,
    reason: Option<String>,
    file_error: Option<String>,
}

#[derive(Serialize)]
struct Request<'a> {
    command: &'a [Value],
    request_id: u64,
}

/// Parses one line from mpv.
pub(crate) fn parse(line: &str) -> Result<Incoming, ParseError> {
    let raw: Raw = serde_json::from_str(line)?;
    if let Some(event) = raw.event {
        let event = match event.as_str() {
            "property-change"
                if raw.id == Some(PAUSE_OBSERVER) && raw.name.as_deref() == Some("pause") =>
            {
                raw.data
                    .as_bool()
                    .map_or(MpvEvent::Other, MpvEvent::PauseChanged)
            }
            "seek" => MpvEvent::Seek,
            "playback-restart" => MpvEvent::PlaybackRestart,
            "start-file" => MpvEvent::StartFile,
            "file-loaded" => MpvEvent::FileLoaded,
            "end-file" => MpvEvent::EndFile {
                reason: raw.reason.unwrap_or_default(),
                file_error: raw.file_error,
            },
            _ => MpvEvent::Other,
        };
        return Ok(Incoming::Event(event));
    }
    if let Some(request_id) = raw.request_id {
        let result = match raw.error.as_deref() {
            Some("success") => Ok(raw.data),
            Some(other) => Err(other.to_owned()),
            None => Err("reply without an error field".to_owned()),
        };
        return Ok(Incoming::Reply { request_id, result });
    }
    Err(ParseError::Unrecognized)
}

/// One request line, newline included: `{"command":[...],"request_id":N}\n`.
pub(crate) fn encode(request_id: u64, command: &[Value]) -> String {
    let request = Request {
        command,
        request_id,
    };
    // A map of strings and JSON values always serializes; fall back to an
    // empty line (which mpv ignores) rather than panic.
    let mut line = serde_json::to_string(&request).unwrap_or_default();
    line.push('\n');
    line
}

/// `Millis(6400)` -> `"6.400"`: exact decimal, no float cast.
pub(crate) fn seek_target(position: Millis) -> String {
    format!("{}.{:03}", position.0 / 1000, position.0 % 1000)
}

/// mpv seconds (any JSON number) -> rounded ms, negatives -> 0; `None` if not a number.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "rounded and clamped to >= 0; `as` saturates above u64::MAX"
)]
pub(crate) fn seconds_to_millis(value: &Value) -> Option<Millis> {
    Some(Millis((value.as_f64()? * 1000.0).round().max(0.0) as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(request_id: u64, result: Reply) -> Incoming {
        Incoming::Reply { request_id, result }
    }

    fn event(e: MpvEvent) -> Incoming {
        Incoming::Event(e)
    }

    #[test]
    fn parses_verified_lines() {
        let cases: Vec<(&str, Incoming)> = vec![
            (
                r#"{"request_id":1,"error":"success"}"#,
                reply(1, Ok(Value::Null)),
            ),
            (
                r#"{"data":9.960000,"request_id":5,"error":"success"}"#,
                reply(5, Ok(json!(9.96))),
            ),
            (
                r#"{"request_id":2,"error":"property unavailable"}"#,
                reply(2, Err("property unavailable".to_owned())),
            ),
            (
                r#"{"event":"property-change","id":1,"name":"pause","data":true}"#,
                event(MpvEvent::PauseChanged(true)),
            ),
            (
                r#"{"event":"property-change","id":2,"name":"pause","data":true}"#,
                event(MpvEvent::Other),
            ),
            (r#"{"event":"seek"}"#, event(MpvEvent::Seek)),
            (
                r#"{"event":"playback-restart"}"#,
                event(MpvEvent::PlaybackRestart),
            ),
            (r#"{"event":"file-loaded"}"#, event(MpvEvent::FileLoaded)),
            (
                r#"{"event":"start-file","playlist_entry_id":1}"#,
                event(MpvEvent::StartFile),
            ),
            (
                r#"{"event":"end-file","reason":"error","playlist_entry_id":1,"file_error":"loading failed"}"#,
                event(MpvEvent::EndFile {
                    reason: "error".to_owned(),
                    file_error: Some("loading failed".to_owned()),
                }),
            ),
            (
                r#"{"event":"end-file","reason":"stop","playlist_entry_id":3}"#,
                event(MpvEvent::EndFile {
                    reason: "stop".to_owned(),
                    file_error: None,
                }),
            ),
            (r#"{"event":"video-reconfig"}"#, event(MpvEvent::Other)),
        ];
        for (line, expected) in cases {
            assert_eq!(parse(line).unwrap(), expected, "line: {line}");
        }
    }

    #[test]
    fn rejects_bad_lines() {
        assert!(matches!(parse("not json"), Err(ParseError::Json(_))));
        assert!(matches!(
            parse(r#"{"foo":1}"#),
            Err(ParseError::Unrecognized)
        ));
    }

    #[test]
    fn encodes_with_fixed_key_order() {
        let line = encode(7, &[json!("seek"), json!("6.400"), json!("absolute+exact")]);
        assert_eq!(
            line,
            "{\"command\":[\"seek\",\"6.400\",\"absolute+exact\"],\"request_id\":7}\n"
        );
    }

    #[test]
    fn formats_seek_targets() {
        for (ms, text) in [
            (0, "0.000"),
            (5, "0.005"),
            (6_400, "6.400"),
            (1_234_567, "1234.567"),
            (5_400_000, "5400.000"),
        ] {
            assert_eq!(seek_target(Millis(ms)), text);
        }
    }

    #[test]
    fn converts_seconds() {
        for (value, expected) in [
            (json!(9.96), Some(Millis(9_960))),
            (json!(6.4), Some(Millis(6_400))),
            (json!(0.0005), Some(Millis(1))),
            (json!(0), Some(Millis(0))),
            (json!(-0.02), Some(Millis(0))),
            (json!(1e30), Some(Millis(u64::MAX))),
            (json!("x"), None),
            (Value::Null, None),
        ] {
            assert_eq!(seconds_to_millis(&value), expected, "value: {value}");
        }
    }
}
