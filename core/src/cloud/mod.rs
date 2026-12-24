// Remote control over the internet: this machine's device identity, the account's device chain, and (in the modules
// that follow) the session with auth.odahcam.com and the relay at hangar.odahcam.com.
pub mod chain;
pub mod identity;
pub mod link;
pub mod oauth;
pub mod pairing;
pub mod peer;
pub mod secrets;
pub mod service;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

pub(crate) fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn unb64(s: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s).ok()
}

/// This machine's clock (ms), as remote control reads it. Debug builds add the ms in the file HANGAR_CLOCK_OFFSET
/// names, read each time: the suites set a machine's clock wrong, and right again, without touching the computer's.
pub(crate) fn clock_ms() -> i64 {
    let offset = if cfg!(debug_assertions) {
        std::env::var_os("HANGAR_CLOCK_OFFSET").and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0)
    } else {
        0
    };
    chrono::Utc::now().timestamp_millis().saturating_add(offset)
}

#[cfg(test)]
mod oauth_tests;
#[cfg(test)]
mod pairing_tests;
#[cfg(test)]
mod peer_tests;
#[cfg(test)]
mod tests;
