//! The Program Resume Protocol (OSC 7577, revision 0.6: https://www.superlogical.com/rex/docs/build/program-resume).
//! A program tells its terminal the command that brings it back; a terminal that keeps its terminals (hc's keep)
//! starts that command again, in the same terminal, when it recovers it. The account's SessionStart hook reports, for
//! the claude it runs under, the resume helper with the session's id; SessionEnd clears it when the person quits. So a
//! session comes back where it ran with nothing typed into a shell.
//!
//! A report is `OSC 7577 ; body ST`: `key=value` pairs joined by `:`, `argv` its elements in base64 joined by `,`,
//! `cwd` in base64, and last `mac`, the SHA-256 of `body:token` in hex. The token is the terminal's, in OSC7577_TOKEN:
//! without it nothing is sent.
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use sha2::{Digest, Sha256};
use std::path::Path;

const TOKEN: &str = "OSC7577_TOKEN";
/// Limits every terminal takes (the spec's minimums): the whole sequence, and argv's elements.
const MAX_LEN: usize = 2048;
const MAX_ARGV: usize = 64;

/// Text the protocol can carry: no control characters (C0, DEL, C1).
fn plain(s: &str) -> bool {
    !s.chars().any(|c| (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)))
}

/// The body reporting `argv` (run in `cwd`, when given) for process `pid`; None when the spec can't carry it.
pub(crate) fn report_body(pid: u32, time: u64, argv: &[String], cwd: Option<&str>) -> Option<String> {
    let first = argv.first()?;
    if argv.len() > MAX_ARGV || first.is_empty() || !argv.iter().all(|a| plain(a)) {
        return None;
    }
    // The first element is a bare name or an absolute path, never relative.
    if first.contains(['/', '\\']) && !Path::new(first).is_absolute() {
        return None;
    }
    let mut body = format!("pid={pid}:time={time}:argv={}", argv.iter().map(|a| STANDARD.encode(a)).collect::<Vec<_>>().join(","));
    if let Some(cwd) = cwd.filter(|c| plain(c) && Path::new(c).is_absolute()) {
        body += &format!(":cwd={}", STANDARD.encode(cwd));
    }
    Some(body)
}

/// The body clearing what process `pid` reported.
pub(crate) fn clear_body(pid: u32, time: u64) -> String {
    format!("pid={pid}:time={time}:clear=1")
}

/// The sequence for `body`, signed with `token`; None when it's longer than every terminal takes.
pub(crate) fn sequence(body: &str, token: &str) -> Option<String> {
    let mac: String = Sha256::digest(format!("{body}:{token}").as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    let s = format!("\x1b]7577;{body}:mac={mac}\x1b\\");
    (s.len() <= MAX_LEN).then_some(s)
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Writes `body` to process `pid`'s terminal, if it handed out a token. A report the spec can't carry clears instead,
/// so an older command isn't resumed in its place.
fn send(body: Option<String>, pid: u32) {
    let Some(token) = std::env::var(TOKEN).ok().filter(|t| !t.is_empty()) else { return };
    let body = body.unwrap_or_else(|| clear_body(pid, now()));
    let Some(s) = sequence(&body, &token).or_else(|| sequence(&clear_body(pid, now()), &token)) else { return };
    write_terminal(pid, s.as_bytes());
}

/// The hook's output goes to claude, not the terminal, and Claude Code runs hooks without a controlling terminal (no
/// /dev/tty): the sequence goes to claude's own terminal device, as `ps` names it.
#[cfg(unix)]
fn write_terminal(pid: u32, bytes: &[u8]) {
    use std::io::Write;
    let tty = crate::proc::run("/bin/ps", &["-o", "tty=", "-p", &pid.to_string()], std::time::Duration::from_secs(5)).out;
    let tty = tty.trim();
    if tty.is_empty() || tty.starts_with('?') || !tty.chars().all(|c| c.is_ascii_alphanumeric() || c == '/') {
        return;
    }
    let path = if tty.starts_with('/') { tty.to_string() } else { format!("/dev/{tty}") };
    if let Ok(mut t) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = t.write_all(bytes);
    }
}

#[cfg(windows)]
fn write_terminal(_: u32, bytes: &[u8]) {
    use std::io::Write;
    if let Ok(mut con) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
        let _ = con.write_all(bytes);
    }
}

#[cfg(not(any(unix, windows)))]
fn write_terminal(_: u32, _: &[u8]) {}

/// The claude process session `id` runs in: the nearest of the caller's ancestors that Claude Code noted for it
/// (`sessions/<pid>.json` in the account's folder).
fn owner(id: &str, account: &Path) -> Option<u32> {
    let parents: std::collections::HashMap<u32, u32> = crate::proc::parents().into_iter().collect();
    let mut p = std::process::id();
    for _ in 0..16 {
        p = *parents.get(&p).filter(|&&q| q > 1 && q != p)?;
        let noted = std::fs::read_to_string(account.join("sessions").join(format!("{p}.json"))).ok();
        let noted = noted.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        if noted.is_some_and(|v| v["sessionId"] == id) {
            return Some(p);
        }
    }
    None
}

/// The account the hook runs under: CLAUDE_CONFIG_DIR, else the default one.
fn account() -> std::path::PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR").filter(|d| !d.is_empty()).map(Into::into).unwrap_or_else(|| crate::home().join(".claude"))
}

/// SessionStart: the resume helper for session `id`, in `cwd`, reported for the claude it runs in.
pub fn report_session(id: &str, cwd: Option<&str>) {
    if std::env::var_os(TOKEN).is_none() || !crate::resume::valid_id(id) {
        return;
    }
    let account = account();
    let Some(pid) = owner(id, &account) else { return };
    let config = Some(account.as_path()).filter(|d| !crate::accounts::is_default(d));
    let body = crate::resume::argv(id, config).and_then(|argv| report_body(pid, now(), &argv, cwd));
    send(body, pid);
}

/// SessionEnd, when the person quit: what was reported for session `id` is cleared.
pub fn clear_session(id: &str) {
    if std::env::var_os(TOKEN).is_none() {
        return;
    }
    if let Some(pid) = owner(id, &account()) {
        send(Some(clear_body(pid, now())), pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The spec's own example: its MAC over "pid=74877:time=1795543200:clear=1" with the token "dummy-token-replace-me".
    #[test]
    fn mac_is_sha256_of_body_and_token() {
        let s = sequence("pid=74877:time=1795543200:clear=1", "dummy-token-replace-me").unwrap();
        let mac: String = Sha256::digest(b"pid=74877:time=1795543200:clear=1:dummy-token-replace-me").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(s, format!("\x1b]7577;pid=74877:time=1795543200:clear=1:mac={mac}\x1b\\"));
    }

    #[test]
    fn argv_and_cwd_go_in_base64() {
        let argv = vec!["/A/hangar-resume".to_string(), "id".to_string(), "--config".to_string(), "/h/it's a \\ b!".to_string()];
        let b = report_body(7, 9, &argv, Some("/w/it's here")).unwrap();
        assert_eq!(b, format!("pid=7:time=9:argv={}:cwd={}", argv.iter().map(|a| STANDARD.encode(a)).collect::<Vec<_>>().join(","), STANDARD.encode("/w/it's here")));
        assert!(!b.contains(';') && b.split(':').all(|p| p.split_once('=').is_some()), "no ; and only key=value pairs");
    }

    #[test]
    fn what_the_spec_cant_carry_isnt_reported() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(report_body(7, 9, &s(&["rel/path", "x"]), None).is_none(), "a relative first element");
        assert!(report_body(7, 9, &s(&["/bin/x", "a\nb"]), None).is_none(), "a control character");
        assert!(report_body(7, 9, &s(&["/bin/x", "a\u{85}b"]), None).is_none(), "a C1 control");
        assert!(report_body(7, 9, &[], None).is_none());
        assert!(report_body(7, 9, &vec!["x".to_string(); 65], None).is_none(), "more than 64 elements");
        assert!(report_body(7, 9, &s(&["claude", "x"]), Some("relative")).unwrap().find("cwd=").is_none(), "a relative cwd is left out");
        assert!(sequence(&format!("pid=7:time=9:argv={}", "A".repeat(2100)), "t").is_none(), "longer than 2048 bytes");
    }
}
