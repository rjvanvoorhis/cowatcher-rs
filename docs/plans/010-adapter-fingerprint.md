# Plan 010: `adapter-fingerprint` (sampled media fingerprint)

## Context / why

Roadmap item 5 (architecture.md, Roadmap) starts with `adapter-fingerprint`.
Plan 009 wired a stopgap, `SizeFingerprinter` in
`crates/bin-client/src/fingerprint.rs`, that fingerprints a file as
`size:<bytes>`. Any other file of the same size matches too. The user
decided the real fingerprint (architecture.md, Decisions: "Media
fingerprint: file size plus a hash of sampled chunks"): copies are
byte-identical, so a strict check over sampled chunks is safe, and
hashing a multi-GB file in full would be slow.

This plan adds `crates/adapter-fingerprint`, which implements the
existing port `app::client::ports::MediaFingerprinter`, and swaps it into
`bin-client` in place of the stopgap.

**The fingerprint format (settled here; the verifier records it in
architecture.md, the implementer does not).** Both clients must compute
exactly the same string, so every detail below is part of the contract:

- `cw1:<size>:<sha256-hex>`. `<size>` is the file length in bytes, in
  decimal without leading zeros. `<sha256-hex>` is 64 lowercase hex digits.
  The longest result is 4 + 20 + 1 + 64 = 89 characters, under
  `MediaFingerprint::MAX_CHARS` (128), and every character is visible
  ASCII, so `MediaFingerprint::parse` always accepts it.
- `CHUNK` = 1 MiB (1_048_576 bytes) and `SAMPLES` = 16.
- If `size <= SAMPLES * CHUNK` (16 MiB), the hash covers the **whole
  file**: one range `0..size`.
- Otherwise the hash covers 16 ranges of `CHUNK` bytes each, in order:
  `start_i = (size - CHUNK) * i / (SAMPLES - 1)` for `i` in `0..16`,
  using integer division. The first range starts at 0 and the last one
  ends exactly at `size`. Beyond 16 MiB the spacing is more than 1 MiB,
  so ranges never overlap.
- The hash input is the bytes of the ranges concatenated, and nothing
  else. The size is not hashed because it is already in the string.
- A later change to the hash or the sampling gets a new prefix (`cw2`).
  Clients on different versions then see a mismatch, which is safe.

Verified facts (don't re-derive them):
- `sha2` **0.11.3** is the current release, pure Rust (dependencies
  `cfg-if`, `cpufeatures`, `digest` 0.11). It cross-compiles to
  `x86_64-pc-windows-gnu` without a C toolchain. That's why it was chosen
  over `blake3`, which builds C/asm by default; speed doesn't matter for
  16 MiB at most.
- In sha2 0.11, `Sha256` does **not** implement `std::io::Write`, so
  `io::copy(.., &mut hasher)` does not compile. Use
  `use sha2::{Digest, Sha256}; let mut h = Sha256::new(); h.update(&buf[..n]);
  let out = h.finalize();`. `out` is 32 bytes that iterate as `&u8`, and
  hex is `out.iter().map(|b| format!("{b:02x}")).collect::<String>()`. Don't
  add a `hex` crate.
- Known answers, computed with Python's `hashlib` using the rules above.
  The pattern file of length `n` is `(0..=250u8).cycle().take(n)`:

  | File | Fingerprint |
  |---|---|
  | `b"abc"` | `cw1:3:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad` |
  | empty | `cw1:0:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
  | pattern, 16 MiB (16_777_216) | `cw1:16777216:287507f403176f1f5b22b9a4d9cb49f7d7f88ac19e406b5ae87ce109564846bd` |
  | pattern, 16 MiB + 1 (16_777_217) | `cw1:16777217:703c7b8f23361e8871513dfdf3e3c40ccc090dd0deb280aa252c6cc7c7372c77` |
  | pattern, 16 MiB + 1, byte at 15 MiB (15_728_640) XOR 0xff | same as the previous row (byte not sampled) |
  | pattern, 16 MiB + 1, last byte XOR 0xff | `cw1:16777217:4470231aee78ef251d69551413795c9d7f7870ed157ed1c12a13dd14f4fd33df` |

  For size 16 MiB + 1, the starts are `i * 1 MiB` for `i` in `0..15`, and
  the last start is `15 MiB + 1`. So the byte at offset 15 MiB is the one
  byte that isn't sampled.
- The workspace `clippy.toml` has no `disallowed-methods`, so `std::fs`
  and `tokio::task::spawn_blocking` are allowed in an adapter. Only
  `domain` and `app` ban I/O.
- `crates/bin-client/src/main.rs` uses `SizeFingerprinter` in exactly
  two places, the `ClientSession::create` and `ClientSession::join` calls
  in `watch`. Nothing else in `bin-client` uses tokio's `fs` feature.
  `bin-e2e` does not use a fingerprinter.

## Skills to load

`ports-and-adapters, rust-idioms, testing-patterns`

## Files to touch (and nothing else)

| Path | Crate / side | Change |
|---|---|---|
| `Cargo.toml` (root) | workspace | add `sha2 = "0.11"` and `adapter-fingerprint = { path = "crates/adapter-fingerprint" }` to `[workspace.dependencies]` |
| `crates/adapter-fingerprint/Cargo.toml` (new) | adapter, client | manifest (step 1) |
| `crates/adapter-fingerprint/src/lib.rs` (new) | adapter, client | `SampledFingerprinter`, `sample_ranges`, `fingerprint_file` (step 2) |
| `crates/adapter-fingerprint/tests/fingerprint.rs` (new) | adapter, client | integration tests on real files (step 3) |
| `crates/bin-client/Cargo.toml` | bin, client | add `adapter-fingerprint`; drop tokio's `fs` feature (step 4) |
| `crates/bin-client/src/main.rs` | bin, client | use `SampledFingerprinter`; remove `mod fingerprint` (step 4) |
| `crates/bin-client/src/fingerprint.rs` | bin, client | **delete** (step 4) |
| `Cargo.lock` | workspace | regenerated by cargo |

**New dependency edges (authorized):** `adapter-fingerprint` -> `app`,
`domain`, and `bin-client` -> `adapter-fingerprint`. **New external
crate:** `sha2` (in an adapter only). `adapter-fingerprint` also uses
`tokio` (already a workspace dependency). No new port, no protocol
message, no change to `domain`, `app`, or `protocol`.

Do NOT modify: `domain`, `app` (the `MediaFingerprinter` port and
`FingerprintError` are final), `protocol`, any other `adapter-*`,
`bin-server`, `bin-e2e`, `scripts/`, `CLAUDE.md`, `docs/architecture.md`,
`.claude/`.

## Steps

### 1. Manifests

Root `Cargo.toml`, `[workspace.dependencies]`: add `sha2 = "0.11"` after
`rustls`, and add
`adapter-fingerprint = { path = "crates/adapter-fingerprint" }` after the
`adapter-player-mpv` line.

`crates/adapter-fingerprint/Cargo.toml`:

```toml
[package]
name = "adapter-fingerprint"
description = "Client-side media fingerprint: file size plus SHA-256 of sampled chunks"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
app.workspace = true
domain.workspace = true
sha2.workspace = true
tokio = { workspace = true, features = ["rt"] }

[dev-dependencies]
tokio = { workspace = true, features = ["rt", "macros"] }

[lints]
workspace = true
```

No `thiserror`: errors are `std::io::Error` internally and the port's
`FingerprintError` at the boundary.

### 2. `src/lib.rs`

The module doc says what the crate does and states the format from
Context in short form (prefix, size, ranges, SHA-256). That doc is the
format's specification in code.

Public items:

```rust
/// Bytes per sampled range.
pub const CHUNK: u64 = 1 << 20;
/// Number of sampled ranges in a file larger than `SAMPLES * CHUNK`.
pub const SAMPLES: u64 = 16;

/// The byte ranges hashed for a file of `size` bytes, in hashing order.
pub fn sample_ranges(size: u64) -> Vec<Range<u64>>;

/// The fingerprint string of the file at `path` (blocking I/O).
///
/// # Errors
/// Any I/O error opening, seeking, or reading the file, and
/// `ErrorKind::UnexpectedEof` if it is shorter than its metadata said.
pub fn fingerprint_file(path: &Path) -> io::Result<String>;

/// Implements `MediaFingerprinter` with `fingerprint_file` on tokio's blocking pool.
#[derive(Debug, Clone, Copy, Default)]
pub struct SampledFingerprinter;
```

`sample_ranges`, with no overflow risk and no `as` casts:

```rust
pub fn sample_ranges(size: u64) -> Vec<Range<u64>> {
    if size <= SAMPLES * CHUNK {
        return vec![0..size];
    }
    let span = size - CHUNK;
    (0..SAMPLES)
        .map(|i| {
            // span * i / (SAMPLES - 1) <= span, so it always fits in u64.
            let start = u64::try_from(u128::from(span) * u128::from(i) / u128::from(SAMPLES - 1))
                .unwrap_or(span);
            start..start + CHUNK
        })
        .collect()
}
```

Doctests on `sample_ranges` (the boundary rows; `const MIB: u64 = 1 << 20;`):
- `sample_ranges(0) == vec![0..0]` and `sample_ranges(3) == vec![0..3]`.
- `sample_ranges(16 * MIB) == vec![0..16 * MIB]`, the last whole-file size.
- `sample_ranges(16 * MIB + 1)`: 16 ranges; `r[0] == 0..MIB`;
  `r[14] == 14 * MIB..15 * MIB`; `r[15] == 15 * MIB + 1..16 * MIB + 1`.
- A 10 GiB size (`10 << 30`): 16 ranges, each `CHUNK` long, the first
  starting at 0, the last ending at `10 << 30`, and each starting at or
  after the previous one's end (`r.windows(2).all(|w| w[0].end <= w[1].start)`).

`fingerprint_file`:
1. `let mut file = File::open(path)?;` and `let size = file.metadata()?.len();`.
   Take the size from the open handle, not from `fs::metadata(path)`.
2. `let mut hasher = Sha256::new();` and a reusable `let mut buf = vec![0_u8; 64 * 1024];`.
3. For each range in `sample_ranges(size)`: `file.seek(SeekFrom::Start(range.start))?`.
   Then read exactly `range.end - range.start` bytes into `buf`, piece by
   piece, calling `hasher.update(&buf[..n])` after each read. One way to
   do this: `let mut part = (&mut file).take(len);` and loop on
   `part.read(&mut buf)`, stopping at `Ok(0)`, retrying on
   `ErrorKind::Interrupted`, and returning any other error. After the
   loop, if `part.limit() != 0`, return
   `io::Error::new(io::ErrorKind::UnexpectedEof, "the file is shorter than its size")`.
4. Return `format!("cw1:{size}:{hex}")`, where `hex` is the lowercase hex
   of `hasher.finalize()` (see Context).

Give `fingerprint_file` no doctest. Its tests need real files and live
in `tests/` (step 3). The doc's `# Errors` section can say "see the
crate's integration tests".

`MediaFingerprinter` for `SampledFingerprinter` (an `async fn` in the
impl works, as in the stopgap):

```rust
impl MediaFingerprinter for SampledFingerprinter {
    async fn fingerprint(&self, path: &Path) -> Result<MediaFingerprint, FingerprintError> {
        let owned = path.to_path_buf();
        let fingerprint = tokio::task::spawn_blocking(move || fingerprint_file(&owned))
            .await
            .map_err(|e| FingerprintError(format!("{}: {e}", path.display())))?
            .map_err(|e| FingerprintError(format!("{}: {e}", path.display())))?;
        MediaFingerprint::parse(&fingerprint).map_err(|e| FingerprintError(e.to_string()))
    }
}
```

The error text starts with the path, the same as the stopgap's.
`bin-client` shows it through `SessionError`'s `Display` ("cannot
fingerprint the file: <path>: <io error>").

### 3. `tests/fingerprint.rs`

Each test writes its own file under `std::env::temp_dir()`, named
`format!("cowatcher-fp-{}-{name}", std::process::id())`, and removes it
before asserting. Remove it even when the result is an error: bind the
result first, then remove the file, then assert. Build the pattern with
`(0..=250_u8).cycle().take(n).collect::<Vec<u8>>()`, so there are no
casts. Use synchronous `std::fs` for setup.

Tests, each checked against the Context table:
1. `abc_is_the_whole_file_sha256`: `fingerprint_file` on `b"abc"`.
2. `an_empty_file_has_the_empty_hash`.
3. `sixteen_mib_is_hashed_whole`: pattern, 16 MiB.
4. `one_byte_more_is_sampled`: pattern, 16 MiB + 1.
5. `an_unsampled_byte_does_not_change_it`: 16 MiB + 1 with byte
   15_728_640 flipped; equals row 4's value.
6. `the_last_byte_is_sampled`: 16 MiB + 1 with the last byte flipped.
7. `the_port_returns_a_media_fingerprint` (`#[tokio::test]`, with
   `use app::client::ports::MediaFingerprinter;`):
   `SampledFingerprinter.fingerprint(&path).await` on `b"abc"`; then
   `.as_str()` equals row 1's value.
8. `a_missing_file_names_the_path` (`#[tokio::test]`): the path
   `/no/such/cowatcher-file.mkv` gives `Err(FingerprintError(msg))`, and
   `msg` contains the path.
9. `a_directory_is_an_error`: `fingerprint_file(&std::env::temp_dir())`
   is `Err`. On Linux the open succeeds and the read fails with
   `EISDIR`; on Windows the open fails. Assert only `is_err()`.

### 4. `bin-client`

- `Cargo.toml`: add `adapter-fingerprint.workspace = true` after
  `adapter-player-mpv`. Remove `"fs"` from tokio's feature list. Nothing
  else uses it; if the build says otherwise, put it back and say so in the
  report.
- `src/main.rs`: remove `mod fingerprint;` and
  `use fingerprint::SizeFingerprinter;`, add
  `use adapter_fingerprint::SampledFingerprinter;`, and pass
  `SampledFingerprinter` in place of `SizeFingerprinter` in the two
  `ClientSession` calls in `watch`. Update any comment in `main.rs` that
  mentions the stopgap or `size:` (`grep -n "size:\|stopgap\|Size" crates/bin-client/src`).
- Delete `crates/bin-client/src/fingerprint.rs`, including its tests.

## Acceptance checks

- `scripts/check.sh` passes. `check-deps.py` accepts the new crate:
  `adapter-` name, edges only to `app` and `domain`.
- `cargo test -p adapter-fingerprint` passes: doctests covering all five
  `sample_ranges` rows from step 2, and the nine integration tests. The values
  match the Context table character for character.
- `grep -rn "SizeFingerprinter\|size:" crates/` finds nothing, apart
  from unrelated `size:` text if any exists; report what it finds.
- `cargo tree -p adapter-fingerprint --depth 1` shows only `app`,
  `domain`, `sha2`, and `tokio`.
- By hand (optional; the verifier may do it): build, then
  `target/debug/cowatcher-client --name A --file <video>` and
  `--join <code>` with the same file in two terminals.
  `RUST_LOG=debug` shows no mismatch warning, and with a different file
  the joiner prints "your file doesn't match the room's active item".

## Out of scope

- The server passphrase and chat (the rest of roadmap 5).
- Caching fingerprints, progress output, or hashing on a background task
  while mpv starts.
- Anything Windows-specific (the named pipe, packaging).
- Changing `MediaFingerprinter`, `FingerprintError`, `ClientSession`, or
  the fakes in `app::testing`.
- Recording the format in architecture.md (the verifier does that).

## Risks / notes for the implementer

- **The known answers are the contract.** If a test value differs, the
  implementation is wrong, not the table. Check these, in order: the
  whole-file threshold is `<=`, not `<`; start offsets use integer
  division of `span * i` (multiply first, then divide); the size is
  **not** fed to the hasher; the hex is lowercase and 2-digit padded; the
  string is `cw1:` + decimal size + `:` + hex.
- `io::copy` into the hasher won't compile with sha2 0.11 (no
  `io::Write`). Use `update` (see Context). Don't add sha2's features or
  the `digest` crate to work around it.
- `(&mut file).take(len)` borrows `file` mutably, so drop `part` (end its
  scope) before the next `seek`. A block per range does that.
- An `as` cast (`i as u64`, `n as u64`) trips clippy pedantic. The
  sketches avoid all casts, and `n` from `read` only indexes `buf`.
- 16 MiB test files take a moment to write. That's expected; don't make
  them smaller, because the boundary is the point of those tests.
- Fingerprints computed by the stopgap (`size:…`) will no longer match
  the new ones. Both users upgrade together before deployment, so
  there's nothing to migrate.

## Routing log

- **Implementer:** `plan-implementer` agent; one round-trip, no follow-ups.
  About 50k tokens, 6 tool uses, about 63 s.
- **Deviations (all accepted, all to satisfy clippy pedantic):**
  `sample_ranges` builds its one-range result with
  `std::iter::once(0..size).collect()` instead of `vec![0..size]`
  (`single_range_in_vec_init`); the hex is built with `fold` and `write!`
  instead of `map(format!).collect()` (`format_collect`), with identical
  output; and `tests/fingerprint.rs` has a file-level
  `#![expect(clippy::unwrap_used, reason = ...)]`, because
  `allow-unwrap-in-tests` doesn't cover a helper outside a `#[test]` fn.
  There was no scope creep, and nothing outside "Files to touch" changed.
- **Verification (re-run by the verifier):** `scripts/check.sh` passed
  (fmt, clippy, 287 tests passed with 1 ignored, deps).
  `cargo test -p adapter-fingerprint` passed (9 integration tests, plus 1
  doctest covering all five `sample_ranges` rows), and every known answer
  matches the plan's table. `cargo tree --depth 1` shows `app`, `domain`,
  `sha2` 0.11.3, and `tokio`. The `SizeFingerprinter` grep is clean.
- **Not run:** the optional hand test with two clients, mpv, and a real
  video.
- **Docs:** architecture.md now has the `cw1` format in Decisions (the
  stopgap entry is marked as replaced), and its status line, Roadmap, and
  Crate layout show plan 010 as done. The status line also said "no client
  binary yet", stale since plan 009, which is fixed too.
