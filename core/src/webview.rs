// Opening the app's webview when the last Hangar's still holds its profile: on Windows, one that just quit lets go of it
// a moment after, and until then creating another fails (docs/decisions.md).
use std::time::{Duration, Instant};

/// HRESULT_FROM_WIN32(ERROR_BUSY), "The requested resource is in use.", as WebView2 answers it.
pub const HELD: &str = "0x800700AA";
const FOR: Duration = Duration::from_secs(10);
const EVERY: Duration = Duration::from_millis(250);

/// `attempt` until it opens, for up to 10 s while the profile is held; any other error is returned at once. `attempt`
/// is told whether it is a retry.
pub fn open<T>(attempt: impl FnMut(bool) -> Result<T, String>) -> Result<T, String> {
    open_within(FOR, EVERY, attempt)
}

fn open_within<T>(within: Duration, every: Duration, mut attempt: impl FnMut(bool) -> Result<T, String>) -> Result<T, String> {
    let start = Instant::now();
    let mut retry = false;
    loop {
        match attempt(retry) {
            Err(e) if e.contains(HELD) && start.elapsed() < within => std::thread::sleep(every),
            r => return r,
        }
        retry = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUSY: &str = "failed to create webview: WebView2 error: WindowsError(Error { code: HRESULT(0x800700AA), message: \"The requested resource is in use.\" })";

    fn quick<T>(attempt: impl FnMut(bool) -> Result<T, String>) -> Result<T, String> {
        open_within(Duration::from_millis(60), Duration::from_millis(5), attempt)
    }

    #[test]
    fn a_held_profile_is_tried_again_until_it_opens() {
        let mut told = vec![];
        let r = quick(|retry| {
            told.push(retry);
            if told.len() < 3 { Err(BUSY.into()) } else { Ok(7) }
        });
        assert_eq!((r, told), (Ok(7), vec![false, true, true]));
    }

    #[test]
    fn one_never_let_go_ends_with_its_error() {
        let start = Instant::now();
        assert_eq!(quick(|_| Err::<(), _>(BUSY.into())), Err(BUSY.into()));
        assert!(start.elapsed() >= Duration::from_millis(60));
    }

    #[test]
    fn another_error_is_not_tried_again() {
        let mut n = 0;
        let r = quick(|_| { n += 1; Err::<(), _>("no WebView2 runtime".into()) });
        assert_eq!((r, n), (Err("no WebView2 runtime".into()), 1));
    }
}
