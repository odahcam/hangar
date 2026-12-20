//! Hangar's session hooks, optional and per account. Claude Code runs `hangar-resume --session-start` whenever a session
//! starts (after /clear and /resume too): the helper tells the terminal how to bring the session back (osc7577.rs) and
//! notes the session on the hc terminal it runs in, the way the tick does (herdr.rs), at once and with Hangar closed.
//! `hangar-resume --session-end`, when the person quits, clears what was told. They sit in the account's settings.json
//! beside the person's own hooks; only Hangar's entries are ever added or removed.
use crate::accounts::edit_settings;
use crate::herdr;
use crate::ApiResult;
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const FLAG: &str = "--session-start";
const END: &str = "--session-end";
/// Claude Code waits for the hook before the session starts.
const WAIT: Duration = Duration::from_secs(5);

/// A hook command of Hangar's for `flag`, from this install or an earlier one somewhere else.
fn ours_for(command: &str, flag: &str) -> bool {
    command.contains("hangar-resume") && command.contains(flag)
}

fn ours(command: &str) -> bool {
    ours_for(command, FLAG)
}

fn commands(group: &Value) -> impl Iterator<Item = &str> {
    group["hooks"].as_array().into_iter().flatten().filter_map(|h| h["command"].as_str())
}

pub(crate) fn installed(dir: &Path) -> bool {
    let Ok(text) = fs::read_to_string(dir.join("settings.json")) else { return false };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return false };
    v["hooks"]["SessionStart"].as_array().into_iter().flatten().any(|g| commands(g).any(ours))
}

/// Claude Code runs hook commands in a POSIX shell (Git Bash on Windows). On Windows the path goes in double quotes
/// with forward slashes, which cmd reads the same way.
fn quote(s: &str) -> String {
    if cfg!(windows) {
        let s = s.replace('\\', "/");
        let mut q = String::from('"');
        for c in s.chars() {
            if matches!(c, '"' | '$' | '`' | '\\') {
                q.push('\\');
            }
            q.push(c);
        }
        q + "\""
    } else {
        crate::open::posix_quote(s)
    }
}

fn command(flag: &str, hc: Option<&str>) -> ApiResult<String> {
    let helper = crate::resume::helper().ok_or_else(|| crate::ApiError(500, "no_helper".into()))?;
    let mut c = format!("{} {flag}", quote(&helper.to_string_lossy()));
    if let Some(hc) = hc {
        c += &format!(" --hc {}", quote(hc));
    }
    Ok(c)
}

/// Whether the account's hooks are already what `set(dir, true, hc)` writes: each of Hangar's events has exactly this
/// install's command.
pub(crate) fn current(dir: &Path, hc: Option<&str>) -> bool {
    let Ok(text) = fs::read_to_string(dir.join("settings.json")) else { return false };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return false };
    let (Ok(start), Ok(end)) = (command(FLAG, hc), command(END, None)) else { return false };
    [("SessionStart", FLAG, start), ("SessionEnd", END, end)].iter().all(|(event, flag, want)| {
        let ours: Vec<&str> = v["hooks"][*event].as_array().into_iter().flatten().flat_map(commands).filter(|c| ours_for(c, flag)).collect();
        ours == [want.as_str()]
    })
}

/// Adds or removes Hangar's hooks (any earlier ones of Hangar's go either way), hc being the path set in Settings.
pub(crate) fn set(dir: &Path, on: bool, hc: Option<&str>) -> ApiResult<()> {
    let entries = [("SessionStart", FLAG, on.then(|| command(FLAG, hc)).transpose()?), ("SessionEnd", END, on.then(|| command(END, None)).transpose()?)];
    edit_settings(dir, |obj| {
        let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
        let Some(hooks) = hooks.as_object_mut() else { return };
        for (event, flag, entry) in &entries {
            let list = hooks.entry(*event).or_insert_with(|| json!([]));
            let Some(groups) = list.as_array_mut() else { continue };
            for g in groups.iter_mut() {
                if let Some(list) = g["hooks"].as_array_mut() {
                    list.retain(|h| !h["command"].as_str().is_some_and(|c| ours_for(c, flag)));
                }
            }
            // A group left with no hook was Hangar's alone.
            groups.retain(|g| !g["hooks"].as_array().is_some_and(Vec::is_empty));
            if let Some(c) = entry {
                groups.push(json!({ "hooks": [{ "type": "command", "command": c }] }));
            }
            if groups.is_empty() {
                hooks.remove(*event);
            }
        }
        if hooks.is_empty() {
            obj.remove("hooks");
        }
    })
}

/// Claude Code's JSON on stdin, as the hooks get it.
fn input() -> Value {
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    serde_json::from_str(&input).unwrap_or(Value::Null)
}

/// `hangar-resume --session-start [--hc <path>]`, run by the hook: tells the terminal how to bring the session back
/// (osc7577.rs), and notes the session and the terminal's pid on the hc terminal claude runs in, if any. Prints
/// nothing (a SessionStart hook's output goes to the session) and never fails the session.
pub fn session_start(hc: Option<String>) {
    let v = input();
    let Some(id) = v["session_id"].as_str().filter(|i| crate::resume::valid_id(i)) else { return };
    crate::osc7577::report_session(id, v["cwd"].as_str());
    let Some(addr) = std::env::var("HC_TERMINAL_ID").ok().filter(|a| !a.is_empty()) else { return };
    let Some(bin) = herdr::hc(true, hc) else { return };
    let Some(t) = herdr::term(&bin, &addr) else { return };
    herdr::run(&bin, &["label", &t.addr, &format!("{}={id}", herdr::SESSION), &format!("{}={}", herdr::PID, t.pid)], WAIT);
}

/// `hangar-resume --session-end`, run by the hook: when the person quit (`/exit`, Ctrl+D, a logout), the terminal
/// forgets how to bring the session back. Any other end (the terminal lost, a kill) leaves it, to be brought back; and
/// after /clear the new session's SessionStart reports its own.
pub fn session_end() {
    let v = input();
    let quit = matches!(v["reason"].as_str(), Some("prompt_input_exit" | "logout"));
    if let Some(id) = v["session_id"].as_str().filter(|_| quit) {
        crate::osc7577::clear_session(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hook_commands_are_told_apart() {
        assert!(ours("'/Applications/Hangar.app/Contents/MacOS/hangar-resume' --session-start"));
        assert!(!ours("'/Applications/Hangar.app/Contents/MacOS/hangar-resume' id"));
        assert!(!ours("my-hook --session-start"));
    }
}
