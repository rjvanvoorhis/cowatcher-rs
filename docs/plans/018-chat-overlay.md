# Plan 018: Chat over the video (mpv `show-text`)

## Context / why

The user decided that chat is also drawn over the video, so it is visible
when mpv is fullscreen (architecture.md, Decisions, "The window's shape").
This is the small, independent first step before the egui window
(plan 019).

**What changes:**
- **The port:** `MediaPlayer` gains `show_text`.
- **The mpv adapter:** it implements `show_text` with mpv's `show-text`
  command.
- **The session:** when a chat message from *someone else* arrives, it
  shows `Name: text` on the video for 6 s.

**Verified against the mpv manual (https://mpv.io/manual/stable/; do not
re-investigate):**
- **Syntax:** `show-text <text> [<duration>|-1 [<level>]]`. The duration
  is in ms, and the default is `--osd-duration`, which is 1000 ms.
- **Property expansion:** the manual says show-text's string "can contain
  properties, which are expanded". So user-typed `${path}` could leak the
  local file path onto the other screen, or other properties.
  - In array form, prefixes go first as separate strings: "you can first
    pass prefixes as strings (each as separate array item), then the
    command name".
  - The `raw` prefix: "Do not expand properties in string arguments."
  - The manual does not say whether JSON IPC expands by default.
    **Always send the `raw` prefix**, so the default doesn't matter:
    `["raw", "show-text", <text>, <duration_ms>]`.
- **Whether text shows under `--vo=null`** (the tests' mode) is not
  documented. The live test therefore only checks that mpv accepts the
  command (a success reply), not what is on screen.

## Skills to load

`ports-and-adapters`, `testing-patterns`, `rust-idioms`

## Files to touch (and nothing else)

- `crates/app/src/client/ports.rs`: app, client. `MediaPlayer::show_text`
  and the forwarding impls.
- `crates/app/src/testing/client.rs`: `FakePlayer` records shown texts.
- `crates/app/src/client/session.rs` and `session/tests.rs`: app, client.
  Show others' chat.
- `crates/adapter-player-mpv/src/lib.rs` and `tests/player.rs`: adapter,
  client.
- `docs/architecture.md`: the sections in step 5.

**New port method:** `MediaPlayer::show_text`. No new port, protocol
message, dependency edge, or external crate.

**Must NOT be modified:** `domain`, `protocol`, the ws adapters,
`bin-client`, `bin-e2e`, every `Cargo.toml`, and `Cargo.lock`.

## Steps

### 1. `app::client::ports` (client)

```rust
/// Shows `text` over the video for `duration` (an on-screen message; mpv's OSD).
/// Purely cosmetic: callers may ignore `PlayerError::Failed`.
fn show_text(&self, text: &str, duration: Millis)
    -> impl Future<Output = Result<(), PlayerError>> + Send;
```

Add it to the `&P` and `Arc<P>` forwarding impls, in the same style as
`load(&self, path: &Path)`, which already returns a future that borrows an
argument.

### 2. `app::testing::FakePlayer`

- `PlayerState` gains `shown: Vec<(String, Millis)>`.
- `show_text` records `(text.to_owned(), duration)`, or returns
  `Err(Exited)` when exited, like `command`.
- Add `pub fn shown(&self) -> Vec<(String, Millis)>`.
- Extend `FakePlayer`'s doctest with one `show_text` call.

### 3. `app::client::session` (client)

1. **Add the constants,** each with a doc comment:

   ```rust
   /// How long a chat message stays on the video: long enough to read a sentence.
   pub const CHAT_OVERLAY: Millis = Millis(6_000);
   /// The most characters of one message drawn over the video; longer ones end with "…".
   pub const CHAT_OVERLAY_MAX_CHARS: usize = 200;
   ```

2. **In `handle`'s `ServerEvent::Chat` arm,** when
   `receive_chat` returns `Applied` *and* `message.author != self.view.me()`:
   1. Build the overlay text with a private fn
      `overlay_text(message: &ChatMessage) -> String`. It gives
      `"{author_name}: {text}"`, cut to `CHAT_OVERLAY_MAX_CHARS` *chars*
      (not bytes) of the text part, plus `…` when it was cut.
   2. Call `self.player.show_text(&overlay, CHAT_OVERLAY).await`.
   3. Map the result: `Err(PlayerError::Exited)` propagates as today, and
      `Err(PlayerError::Failed(_))` is ignored (cosmetic).

   The notice is still `Notice::Chat(message)`. A stale message, or your
   own (the echo of what you sent), shows nothing on the video. Offline
   handling is unchanged: chat can't arrive while offline.
3. **Tests in `session/tests.rs`:**
   - Another member's message shows exactly `("Ana: hi", CHAT_OVERLAY)`.
   - Your own message shows nothing.
   - A stale (already seen) message shows nothing.
   - A 250-char message is cut to 200 chars plus `…`. Use multi-byte
     chars such as `é` in the test, to prove it cuts by char, not by byte.
   - A `FakePlayer` whose `show_text` fails with `Failed` doesn't end the
     session. Add a small `fail_show_text` switch to `FakePlayer` only if
     needed. Otherwise test this through a unit test of the mapping helper.

### 4. `adapter-player-mpv` (client)

- In `impl MediaPlayer for MpvPlayer`:

  ```rust
  async fn show_text(&self, text: &str, duration: Millis) -> Result<(), PlayerError> {
      // "raw": never expand ${...} in user-typed text (it could reveal properties such as the file path).
      self.request(vec![json!("raw"), json!("show-text"), json!(text), json!(duration.0)])
          .await
          .map(|_| ())
  }
  ```

  Use the same `request` helper and error mapping as the `set_property`
  calls, adapting the return value as needed.
- `tests/player.rs`: add `show_text_is_accepted`, following the existing
  live-test pattern. It skips with the printed reason when mpv isn't
  installed. It starts the player, loads the test file, and asserts
  `player.show_text("Ana: ${path}", Millis(1_000)).await == Ok(())`, then
  shuts down as the others do.

  Note: on this Windows machine mpv is not installed, so the test skips.
  It runs on the Linux machine.

### 5. `docs/architecture.md`

- **Ports, the `MediaPlayer` line:** add `show_text(text, duration)`
  (cosmetic; mpv's OSD, `raw` so no property expansion).
- **Decisions, new bullet "Chat over the video"** (plan 018):
  - Others' messages only.
  - 6 s, 200 chars.
  - `raw` `show-text` (and why).
  - A failed overlay never ends the session.
- **The chat decision (plan 012)** says "Chat over the video (mpv
  `show-text`) is a follow-up". Change it to "...is drawn too (plan 018)".
  Do the same in Roadmap item 5's sentence.

## Acceptance checks

- `bash scripts/check.sh` passes all four steps.
- `cargo test -p app client::session` includes the five new cases.
- `cargo test -p adapter-player-mpv --test player` compiles, and
  `show_text_is_accepted` skips here (no mpv). On Linux it must pass:
  record that as deferred.
- `git diff --stat` touches only the files listed.

## Out of scope

- Showing presence or reconnect notices on the video.
- Styling and positioning the OSD.
- The egui window (plan 019).
- Open question 10.

## Risks / notes for the implementer

- **`&str` in an RPIT future:** the forwarding impls return
  `(**self).show_text(text, duration)`. The lifetime elision matches
  `load`'s `&Path`. If the compiler asks for `+ '_` or `use<..>`, copy what
  `load` does. Don't switch to `String` unless `load`'s pattern can't
  compile here.
- **Do not drop `raw`** to "simplify". It is the security point of this
  plan.
- **Char cutting:** use `.chars().take(n)` (and `.count()`). Never slice
  by byte index.

## Routing log

- **Implementer:** `plan-implementer` (Sonnet), 1 round-trip, about 86k
  tokens, 22 tool uses, about 8 minutes.
- **Verification (Opus):** read the mpv `show_text`, `overlay_text` and the
  session's chat arm against the plan.
  - The `raw` prefix is kept, and the text is cut by chars.
  - Only others' messages are shown.
  - `Exited` propagates and `Failed` is ignored.
  - There is no new `#[allow]` or `#[expect]`, and nothing outside "Files
    to touch" changed.
- **Deviations, accepted:**
  - `FakePlayer::fail_show_text()` was added to test the `Failed` case.
  - One extra test checks that `Exited` propagates.
- **Checks (re-run here):** `scripts/check.sh` passes 4/4, with 403 tests.
- **Deferred to the Linux machine:** `show_text_is_accepted` against a live
  mpv. It skips here, with no mpv installed.
