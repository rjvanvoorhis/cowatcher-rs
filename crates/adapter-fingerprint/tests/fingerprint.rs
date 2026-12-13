#![expect(
    clippy::unwrap_used,
    reason = "test helper outside a #[test] fn; a panic fails the test"
)]

use adapter_fingerprint::{SampledFingerprinter, fingerprint_file};
use app::client::ports::{FingerprintError, MediaFingerprinter};
use std::path::PathBuf;

const MIB: usize = 1 << 20;
const ABC: &str = "cw1:3:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const EMPTY: &str = "cw1:0:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const FULL: &str = "cw1:16777216:287507f403176f1f5b22b9a4d9cb49f7d7f88ac19e406b5ae87ce109564846bd";
const PLUS_ONE: &str =
    "cw1:16777217:703c7b8f23361e8871513dfdf3e3c40ccc090dd0deb280aa252c6cc7c7372c77";
const LAST_FLIPPED: &str =
    "cw1:16777217:4470231aee78ef251d69551413795c9d7f7870ed157ed1c12a13dd14f4fd33df";

fn temp_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("cowatcher-fp-{}-{name}", std::process::id()))
}

fn pattern(n: usize) -> Vec<u8> {
    (0..=250_u8).cycle().take(n).collect()
}

fn fingerprint_of(name: &str, bytes: &[u8]) -> String {
    let path = temp_path(name);
    std::fs::write(&path, bytes).unwrap();
    let result = fingerprint_file(&path);
    std::fs::remove_file(&path).unwrap();
    result.unwrap()
}

#[test]
fn abc_is_the_whole_file_sha256() {
    assert_eq!(fingerprint_of("abc", b"abc"), ABC);
}

#[test]
fn an_empty_file_has_the_empty_hash() {
    assert_eq!(fingerprint_of("empty", b""), EMPTY);
}

#[test]
fn sixteen_mib_is_hashed_whole() {
    assert_eq!(fingerprint_of("full", &pattern(16 * MIB)), FULL);
}

#[test]
fn one_byte_more_is_sampled() {
    assert_eq!(fingerprint_of("plus1", &pattern(16 * MIB + 1)), PLUS_ONE);
}

#[test]
fn an_unsampled_byte_does_not_change_it() {
    let mut bytes = pattern(16 * MIB + 1);
    bytes[15 * MIB] ^= 0xff;
    assert_eq!(fingerprint_of("unsampled", &bytes), PLUS_ONE);
}

#[test]
fn the_last_byte_is_sampled() {
    let mut bytes = pattern(16 * MIB + 1);
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    assert_eq!(fingerprint_of("last", &bytes), LAST_FLIPPED);
}

#[tokio::test]
async fn the_port_returns_a_media_fingerprint() {
    let path = temp_path("port");
    std::fs::write(&path, b"abc").unwrap();
    let result = SampledFingerprinter.fingerprint(&path).await;
    std::fs::remove_file(&path).unwrap();
    assert_eq!(result.unwrap().as_str(), ABC);
}

#[tokio::test]
async fn a_missing_file_names_the_path() {
    let path = std::path::Path::new("/no/such/cowatcher-file.mkv");
    let Err(FingerprintError(msg)) = SampledFingerprinter.fingerprint(path).await else {
        panic!("expected an error");
    };
    assert!(msg.contains("/no/such/cowatcher-file.mkv"), "{msg}");
}

#[test]
fn a_directory_is_an_error() {
    assert!(fingerprint_file(&std::env::temp_dir()).is_err());
}
