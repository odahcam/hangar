// Claude sessions in herdr-core (`hc`) terminals come back after the computer restarts. hc's recovery (`hc keep`)
// replaces a lost program with a fresh shell and never reruns it, so Hangar keeps a note on each terminal, in hc labels:
// the session running in it (hangar.session) and the terminal's pid at the time (hangar.pid). A recovered terminal has
// a new pid; one whose claude just exited keeps its pid, and its note is dropped. A recovered terminal whose shell sits
// at its prompt gets the session's resume line typed into it, in the same pane: on the tick, from the global button
// and `Hangar --restore`, and from the session's own Resume.
// The tick restores on its own only for a while after Hangar starts from the login item, when the computer has just
// started and nobody is typing into a shell yet, or with Settings' restoring on its own (off by default). The line is
// typed with `hc send`, which waits for a draft the person is typing and then submits it to whatever runs in the
// terminal by then: a tick while someone works could put it into a program they just opened (ssh, a password prompt).
// Settings (in meta): the integration on or off (off drops the notes and leaves Resume opening a tab), restoring on
// the tick or only when asked, and the hc to call.
use crate::{db, proc};
use crate::{ApiError, ApiResult, Hangar};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) const SESSION: &str = "hangar.session";
pub(crate) const PID: &str = "hangar.pid";
const TICK: Duration = Duration::from_secs(15);
const HC_WAIT: Duration = Duration::from_secs(10);
const ON: &str = "herdr_on";
const AUTO: &str = "herdr_auto";
const HC_PATH: &str = "herdr_hc";
/// How long after a start from the login item the tick restores on its own.
const LOGIN_RESTORE: Duration = Duration::from_secs(10 * 60);

/// The notes were dropped since the integration went off; the tick drops them once, then leaves hc alone.
static FORGOTTEN: AtomicBool = AtomicBool::new(false);

pub(crate) struct Term {
    pub addr: String,
    pub pid: u32,
    /// The terminal's foreground process; equal to `pid` when its own shell sits at the prompt.
    pub fg_pid: Option<u32>,
    pub fg_name: String,
    /// The foreground process's command line.
    pub fg_argv: Vec<String>,
    /// On Windows, a program running under the terminal's shell (see under_shell): hc reports the shell in front there
    /// even while a program runs, so the foreground doesn't say whether the shell is at its prompt.
    pub child: Option<String>,
    labels: HashMap<String, String>,
}

/// Whether the foreground can't tell the shell's prompt from a program it runs, as with hc on Windows; then what runs
/// under the shell is looked at instead. HANGAR_HC_CHILDREN does it elsewhere in a debug build, for the tests. Not on
/// macOS and Linux: a prompt's own helpers (gitstatusd) run under the shell while it waits.
fn under_shell() -> bool {
    cfg!(windows) || (cfg!(debug_assertions) && std::env::var_os("HANGAR_HC_CHILDREN").is_some())
}

impl Term {
    fn label(&self, k: &str) -> Option<&str> {
        self.labels.get(k).map(String::as_str).filter(|v| !v.is_empty())
    }
    fn noted_session(&self) -> Option<&str> {
        self.label(SESSION)
    }
    /// The terminal's own shell sits at its prompt: in front, with nothing running under it (where that is looked at).
    fn at_prompt(&self) -> bool {
        self.fg_pid == Some(self.pid) && self.child.is_none()
    }
    /// Its noted claude was lost with the terminal's program and the new shell is at its prompt.
    fn recovered(&self) -> bool {
        self.noted_session().is_some() && self.label(PID) != Some(&self.pid.to_string()) && self.at_prompt()
    }
}

/// hc to call: HANGAR_HC (empty: off), else the path set in Settings, else where hc installs itself (a GUI app's PATH
/// doesn't reach ~/.local/bin), else the PATH's absolute entries (see open::on_path). A test world (no discovery) leaves the user's hc alone unless one is named.
pub(crate) fn hc(discover: bool, custom: Option<String>) -> Option<String> {
    if let Some(v) = std::env::var_os("HANGAR_HC") {
        return Some(v.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
    }
    if let Some(p) = custom.filter(|p| !p.is_empty()) {
        return Some(p);
    }
    if !discover {
        return None;
    }
    let exe = if cfg!(windows) { "hc.exe" } else { "hc" };
    let installed = crate::home().join(".local/bin").join(exe);
    if installed.exists() {
        return Some(installed.to_string_lossy().into_owned());
    }
    crate::open::on_path(exe)
}

/// hc as the user, not as the terminal Hangar may have been started from: with that terminal's identity, `send` wraps
/// the text in an <hc from=…> tag (which the shell can't parse) and listings follow its scope.
pub(crate) fn run(bin: &str, args: &[&str], timeout: Duration) -> proc::Output {
    let mut c = proc::command(bin);
    for k in ["HC_TERMINAL_ID", "HC_SCOPE", "HC_TERMINAL_SOCKET"] {
        c.env_remove(k);
    }
    proc::run_with(c.args(args), None, timeout)
}

fn json_of(bin: &str, args: &[&str]) -> Option<Value> {
    let o = run(bin, args, HC_WAIT);
    if !o.ok {
        return None;
    }
    serde_json::from_str(&o.out).ok()
}

/// One live terminal, as hc sees it now.
pub(crate) fn term(bin: &str, addr: &str) -> Option<Term> {
    let g = json_of(bin, &["get", addr, "--json"]).filter(|g| g["state"] == "live")?;
    let labels = g["labels"].as_object().map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect()).unwrap_or_default();
    let pid = g["pid"].as_u64()? as u32;
    // Another machine's terminal: its processes aren't here.
    let local = !addr.contains('/');
    Some(Term {
        addr: g["address"].as_str()?.to_string(),
        pid,
        child: if under_shell() && local { proc::descendant(pid) } else { None },
        fg_pid: g["foreground"]["pid"].as_u64().map(|p| p as u32),
        fg_name: g["foreground"]["name"].as_str().unwrap_or("").to_string(),
        fg_argv: g["foreground"]["argv"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect(),
        labels,
    })
}

/// This machine's live terminals. Another machine's (`machine/t7`) aren't restored here.
fn terminals(bin: &str) -> Option<Vec<Term>> {
    let ls = json_of(bin, &["ls", "--json"])?;
    let addrs = ls["terminals"].as_array()?.iter().filter_map(|t| t["address"].as_str()).filter(|a| !a.contains('/'));
    Some(addrs.filter_map(|a| term(bin, a)).collect())
}

/// Where Resume opens a session in herdr, as the person chose it (docs/decisions.md): in herdr-core with no window
/// ("background"), a new tab in a space ({space}; null: a new space here), or a pane beside a tab's ({tab}).
pub(crate) enum Place {
    Background,
    Space(Option<String>),
    Tab(String),
}

impl Place {
    /// The resume body's `herdr`; None when it's left out.
    pub(crate) fn parse(v: &Value) -> ApiResult<Option<Place>> {
        let id = |k: &str| v[k].as_str().filter(|s| !s.is_empty() && s.len() <= 200).map(String::from);
        Ok(Some(match v {
            Value::Null => return Ok(None),
            Value::String(s) if s == "background" => Place::Background,
            Value::Object(o) if o.contains_key("tab") => Place::Tab(id("tab").ok_or_else(|| ApiError(400, "herdr".into()))?),
            Value::Object(o) if o.get("space") == Some(&Value::Null) => Place::Space(None),
            Value::Object(o) if o.contains_key("space") => Place::Space(Some(id("space").ok_or_else(|| ApiError(400, "herdr".into()))?)),
            _ => return Err(ApiError(400, "herdr".into())),
        }))
    }
}

/// Where the herdr space session `id` last ran in is kept (meta).
fn space_key(id: &str) -> String {
    format!("herdr_space:{id}")
}

/// Whether one of these spaces' tabs has terminal `addr` in a pane.
fn has_pane(spaces: &[Value], addr: &str) -> bool {
    let tabs = spaces.iter().flat_map(|s| s["tabs"].as_array().into_iter().flatten());
    tabs.flat_map(|t| t["terminals"].as_array().into_iter().flatten()).any(|t| t["terminal"] == addr)
}

/// What herdr-app said went wrong: it answers on stdout, as JSON ({ "error": ... }).
fn herdr_app_error(o: &proc::Output) -> String {
    let said = serde_json::from_str::<Value>(o.out.trim()).ok().and_then(|v| v["error"].as_str().map(String::from));
    said.or_else(|| Some(o.err.trim().to_string()).filter(|e| !e.is_empty())).unwrap_or_else(|| format!("herdr-app: {}", o.out.trim()))
}

/// One restore at a time: the background pass, Resume and the global button would otherwise each find the same
/// terminal recovered and type into it twice.
static RESTORING: Mutex<()> = Mutex::new(());

/// The terminal pid each running claude descends from. The foreground process won't do: while a tool runs it is the
/// tool, and the note would come and go with it.
fn claude_terminals(claude_pids: &[(String, u32)], term_pids: &[u32]) -> HashMap<u32, String> {
    let parent: HashMap<u32, u32> = proc::parents().into_iter().collect();
    let mut out = HashMap::new();
    for (id, pid) in claude_pids {
        let mut p = *pid;
        for _ in 0..64 {
            if term_pids.contains(&p) {
                out.insert(p, id.clone());
                break;
            }
            match parent.get(&p) {
                Some(&q) if q != p && q != 0 => p = q,
                _ => break,
            }
        }
    }
    out
}

/// POSIX shells and PowerShell; anything else isn't typed into.
fn shell_line(shell: &str, cwd: &str, argv: &[String]) -> Option<String> {
    let name = shell.rsplit(['/', '\\']).next().unwrap_or(shell).trim_start_matches('-').trim_end_matches(".exe").to_ascii_lowercase();
    match name.as_str() {
        "zsh" | "bash" | "sh" | "dash" | "ksh" => {
            let q = crate::open::posix_quote;
            Some(format!("cd {} && {}", q(cwd), argv.iter().map(|a| q(a)).collect::<Vec<_>>().join(" ")))
        }
        "pwsh" | "powershell" => {
            let q = crate::open::pwsh_quote;
            Some(format!("Set-Location -LiteralPath {}; & {}", q(cwd), argv.iter().map(|a| q(a)).collect::<Vec<_>>().join(" ")))
        }
        _ => None,
    }
}

impl Hangar {
    fn herdr_meta(&self, k: &str) -> Option<String> {
        db::get_meta(&self.db(), k).ok().flatten()
    }
    pub(crate) fn herdr_on(&self) -> bool {
        self.herdr_meta(ON).as_deref() != Some("0")
    }
    /// The hc path set in Settings, if any.
    pub(crate) fn herdr_hc_path(&self) -> Option<String> {
        self.herdr_meta(HC_PATH).filter(|p| !p.is_empty())
    }
    /// Settings' restoring on its own: off unless turned on.
    fn herdr_auto(&self) -> bool {
        self.herdr_meta(AUTO).as_deref() == Some("1")
    }
    /// Started by the login item: the tick restores on its own for LOGIN_RESTORE from now (HANGAR_LOGIN_RESTORE_MS
    /// paces it in a debug build, for the tests).
    pub fn restore_after_login(&self) {
        let window = std::env::var("HANGAR_LOGIN_RESTORE_MS").ok().filter(|_| cfg!(debug_assertions)).and_then(|v| v.parse().ok()).map(Duration::from_millis);
        *self.login_restore.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now() + window.unwrap_or(LOGIN_RESTORE));
    }
    /// Whether the tick restores on its own now: Settings say so, or Hangar started from the login item a moment ago.
    fn restoring_on_its_own(&self) -> bool {
        self.herdr_auto() || self.login_restore.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|until| std::time::Instant::now() < until)
    }
    /// hc whether or not the integration is on.
    fn hc_bin(&self) -> Option<String> {
        hc(self.discover, self.herdr_meta(HC_PATH))
    }
    /// hc, with the integration on.
    fn hc(&self) -> Option<String> {
        self.herdr_on().then(|| self.hc_bin()).flatten()
    }

    /// Drops Hangar's notes from this machine's terminals.
    fn herdr_forget(&self) {
        let Some(terms) = self.hc_bin().and_then(|b| terminals(&b).map(|t| (b, t))) else { return };
        let (bin, terms) = terms;
        for t in terms.iter().filter(|t| t.labels.contains_key(SESSION) || t.labels.contains_key(PID)) {
            run(&bin, &["label", &t.addr, &format!("{SESSION}="), &format!("{PID}=")], HC_WAIT);
        }
    }

    /// Notes which session runs in which terminal, drops the notes of claudes that exited, restores recovered terminals
    /// (unless restoring waits to be asked for).
    pub(crate) fn herdr_tick(&self) {
        if !self.herdr_on() {
            if !FORGOTTEN.swap(true, Ordering::SeqCst) {
                self.herdr_forget();
            }
            return;
        }
        FORGOTTEN.store(false, Ordering::SeqCst);
        let Some(bin) = self.hc() else { return };
        let Some(terms) = terminals(&bin) else { return };
        let auto = self.restoring_on_its_own();
        let live: Vec<(String, u32)> = self.live_sessions().into_iter().map(|(id, l)| (id, l.pid)).collect();
        let running = claude_terminals(&live, &terms.iter().map(|t| t.pid).collect::<Vec<_>>());
        for t in &terms {
            let pid = t.pid.to_string();
            if let Some(id) = running.get(&t.pid) {
                if t.noted_session() != Some(id) || t.label(PID) != Some(&pid) {
                    run(&bin, &["label", &t.addr, &format!("{SESSION}={id}"), &format!("{PID}={pid}")], HC_WAIT);
                }
                // The space herdr shows it in, for a Resume after its terminal is gone.
                if let Some(space) = t.label("herdr.space") {
                    if self.herdr_meta(&space_key(id)).as_deref() != Some(space) {
                        let _ = db::set_meta(&self.db(), &space_key(id), space);
                    }
                }
            } else if t.recovered() {
                if !auto {
                    continue;
                }
                if let Err(e) = self.restore_in(&bin, t) {
                    eprintln!("herdr: {}: {e}", t.addr);
                }
            } else if t.noted_session().is_some() && t.label(PID) == Some(&pid) {
                run(&bin, &["label", &t.addr, &format!("{SESSION}="), &format!("{PID}=")], HC_WAIT);
            }
        }
        // Turned off during this pass, which may have written a note after they were dropped: the next tick drops them.
        if !self.herdr_on() {
            FORGOTTEN.store(false, Ordering::SeqCst);
        }
    }

    /// The tick runs whatever the settings say now: each pass reads them, so a change applies without a restart.
    pub fn spawn_herdr(self: &Arc<Self>) {
        let h = Arc::clone(self);
        std::thread::spawn(move || loop {
            h.herdr_tick();
            std::thread::sleep(TICK);
        });
    }

    /// Types the noted session's resume line into the recovered terminal's shell. The note's pid becomes the terminal's
    /// either way: a resume that fails leaves a shell whose note the next tick drops instead of typing again.
    /// The terminal is looked at again under the lock: one no longer recovered was just restored by another caller.
    fn restore_in(&self, bin: &str, seen: &Term) -> Result<(), String> {
        let _one = RESTORING.lock().unwrap_or_else(|e| e.into_inner());
        let Some(t) = term(bin, &seen.addr).filter(Term::recovered) else { return Ok(()) };
        let t = &t;
        let id = t.noted_session().unwrap_or_default().to_string();
        run(bin, &["label", &t.addr, &format!("{PID}={}", t.pid)], HC_WAIT);
        // A session that started after the last scan isn't in the catalog yet.
        // The scan's lock goes before resume_line takes it again: a guard kept to the end of one expression deadlocks.
        let line = match self.resume_line(&id) {
            Err(ApiError(404, _)) => {
                let scanned = self.scan_all(&self.db()).map_err(ApiError::from);
                scanned.and_then(|_| self.resume_line(&id))
            }
            r => r,
        };
        let (cwd, argv) = line.map_err(|ApiError(_, e)| e)?;
        let line = shell_line(&t.fg_name, &cwd, &argv).ok_or_else(|| format!("unsupported shell {}", t.fg_name))?;
        // The lookups above take a while: a program the person opened in that shell meanwhile (ssh, an editor, a
        // password prompt) must not get the line.
        if !term(bin, &t.addr).is_some_and(|n| n.pid == t.pid && n.at_prompt()) {
            return Err("the shell is no longer at its prompt".into());
        }
        // Still a race: hc send holds the line while the person types a draft, then submits it to whatever runs by then,
        // and hc has no send conditioned on the foreground. What it reached is checked after, so a line that went to
        // another program is said, not reported as restored.
        let o = run(bin, &["send", &t.addr, &line], Duration::from_secs(90));
        if !o.ok {
            return Err(o.err.trim().to_string());
        }
        self.landed(bin, &t.addr, t.pid, &id)
    }

    /// After session `id`'s resume line was sent into terminal `addr`'s shell (`shell` its pid): Ok once the session
    /// runs in that terminal for a second, as claude running --resume with its id: in front, or under the terminal's
    /// process (on Windows hc reports the shell in front even while claude runs), or noted as running there. The resume helper,
    /// which takes the id too, is waited past: it can start and claude still fail. An error names the program that got
    /// the line instead, or says the session didn't start. A program's name won't do: a claude or a node REPL the
    /// person had just opened would take the line as its input. It tells a line that went elsewhere from one that
    /// worked; it can't take it back.
    fn landed(&self, bin: &str, addr: &str, shell: u32, id: &str) -> Result<(), String> {
        let resumes = |args: &[String]| args.windows(2).any(|w| w[0] == "--resume" && w[1] == id);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        // Since when the session has been seen up: it has to stay up a moment, as a claude that can't find the session
        // starts and quits.
        let mut since: Option<std::time::Instant> = None;
        loop {
            let now = term(bin, addr);
            let running = self.live_sessions().remove(id).is_some_and(|l| claude_terminals(&[(id.to_string(), l.pid)], &[shell]).contains_key(&shell));
            let in_front = now.as_ref().is_some_and(|n| n.fg_pid != Some(shell) && resumes(&n.fg_argv));
            if running || in_front || (under_shell() && proc::descendant_args(shell).iter().any(|a| resumes(a))) {
                if since.get_or_insert_with(std::time::Instant::now).elapsed() >= Duration::from_secs(1) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(250));
                continue;
            }
            since = None;
            match now.as_ref().and_then(|n| n.fg_pid.map(|p| (p, n))) {
                // The resume helper on its way to claude.
                Some((p, n)) if p != shell && n.fg_argv.iter().any(|a| a == id) && std::time::Instant::now() < end => std::thread::sleep(Duration::from_millis(250)),
                Some((p, n)) if p != shell && n.fg_argv.iter().any(|a| a == id) => return Err("the session didn't start in the terminal".into()),
                Some((p, n)) if p != shell => return Err(format!("the line went to {}, not the shell", n.fg_name)),
                // On Windows the program under the shell is the one that got it, if any.
                _ if std::time::Instant::now() >= end => {
                    let helper = under_shell() && proc::descendant_args(shell).iter().any(|a| a.iter().any(|w| w == id));
                    return Err(match now.and_then(|n| n.child).filter(|_| !helper) {
                        Some(c) => format!("the line went to {c}, not the shell"),
                        None => "the session didn't start in the terminal".into(),
                    })
                }
                _ => std::thread::sleep(Duration::from_millis(250)),
            }
        }
    }

    /// herdr is an opener: the integration is on and hc answers. What hc said is kept a few seconds: every Resume and
    /// openers listing asks, and a hung hc would hold each of them for HC_WAIT.
    pub(crate) fn herdr_available(&self) -> bool {
        static SEEN: Mutex<Option<(std::time::Instant, String, bool)>> = Mutex::new(None);
        let Some(bin) = self.hc() else { return false };
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, b, ok)) = seen.as_ref() {
            if *b == bin && at.elapsed() < Duration::from_secs(10) {
                return *ok;
            }
        }
        let ok = json_of(&bin, &["ls", "--json"]).is_some();
        *seen = Some((std::time::Instant::now(), bin, ok));
        ok
    }

    /// herdr's window app: HANGAR_HERDR_APP (empty: none), else where it installs itself, else the PATH.
    fn herdr_app(&self) -> Option<String> {
        if let Some(v) = std::env::var_os("HANGAR_HERDR_APP") {
            return Some(v.to_string_lossy().into_owned()).filter(|s| !s.is_empty());
        }
        if !self.discover {
            return None;
        }
        let exe = if cfg!(windows) { "herdr-app.exe" } else { "herdr-app" };
        let installed = crate::home().join(".local/bin").join(exe);
        Some(if installed.exists() { installed.to_string_lossy().into_owned() } else { exe.into() })
    }

    /// The executable whose icon herdr shows (a scoop shim points at it in its .shim file).
    #[cfg(windows)]
    pub(crate) fn herdr_app_icon(&self) -> String {
        let Some(bin) = self.herdr_app() else { return String::new() };
        let found = if std::path::Path::new(&bin).is_absolute() {
            Some(std::path::PathBuf::from(&bin))
        } else {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(&bin)).find(|p| p.is_file())
        };
        let Some(exe) = found else { return String::new() };
        let shim = std::fs::read_to_string(exe.with_extension("shim")).ok();
        let target = shim.as_deref().and_then(|s| s.lines().find_map(|l| l.trim().strip_prefix("path")?.trim().strip_prefix('=')))
            .map(|p| p.trim().trim_matches('"').to_string());
        target.unwrap_or_else(|| exe.to_string_lossy().into_owned())
    }

    /// Brings herdr's window forward (macOS: the app, by bundle).
    fn herdr_front(&self) {
        #[cfg(target_os = "macos")]
        if self.discover {
            let _ = proc::run(&crate::platform::macos::open_bin(), &["-b", "dev.herdr.app"], HC_WAIT);
        }
    }

    /// This machine's spaces in herdr's window (another machine's are left out); None when no window is open or there's
    /// no window app (`app` says which: herdr-app ran, or wasn't found).
    fn herdr_spaces(&self) -> (bool, Option<Vec<Value>>) {
        let Some(app) = self.herdr_app() else { return (false, None) };
        let o = run(&app, &["ls"], HC_WAIT);
        if o.missing {
            return (false, None);
        }
        let ls = serde_json::from_str::<Value>(&o.out).ok().filter(|_| o.ok);
        let local = ls.map(|v| v["spaces"].as_array().into_iter().flatten().filter(|s| s["machine"].is_null()).cloned().collect());
        (true, local)
    }

    /// The space Resume suggests for session `session` in `cwd`: the one it last ran in, if it's still there; else the
    /// one with a terminal in the session's folder (or the deepest folder holding it), since a space's own folder
    /// doesn't say where its terminals are; else the one shown, else the first.
    fn herdr_suggest(&self, session: &str, cwd: &str, local: &[Value]) -> Option<String> {
        let cwds: HashMap<String, String> = self.hc().and_then(|b| json_of(&b, &["ls", "--json"])).and_then(|v| {
            Some(v["terminals"].as_array()?.iter().filter_map(|t| Some((t["address"].as_str()?.to_string(), t["cwd"].as_str()?.to_string()))).collect())
        }).unwrap_or_default();
        let depth = |s: &Value| {
            let terms = s["tabs"].as_array().into_iter().flatten().flat_map(|t| t["terminals"].as_array().into_iter().flatten());
            terms.filter_map(|t| cwds.get(t["terminal"].as_str()?)).filter(|c| Path::new(cwd).starts_with(c.as_str())).map(|c| c.len()).max()
        };
        let last = self.herdr_meta(&space_key(session));
        local.iter().find(|s| last.is_some() && s["id"].as_str() == last.as_deref())
            .or_else(|| local.iter().filter_map(|s| Some((depth(s)?, s["active"] == true, s))).max_by_key(|(n, active, _)| (*n, *active)).map(|(.., s)| s))
            .or_else(|| local.iter().find(|s| s["active"] == true))
            .or_else(|| local.first())
            .and_then(|s| s["id"].as_str().map(String::from))
    }

    /// GET /api/herdr-places/<id>: where Resume can open session `id` in herdr, for the person to choose
    /// (docs/decisions.md): whether there's a window app and a window open, this machine's spaces and their tabs, and
    /// the space suggested.
    pub(crate) fn herdr_places(&self, id: &str) -> ApiResult {
        let t = db::get_t(&self.db(), id)?.ok_or_else(|| ApiError(404, "unknown_session".into()))?;
        let (app, local) = self.herdr_spaces();
        let Some(local) = local else { return Ok(json!({ "app": app, "window": false, "spaces": [] })) };
        let suggested = self.herdr_suggest(id, t.cwd.as_deref().unwrap_or(""), &local);
        let spaces: Vec<Value> = local.iter().map(|s| json!({ "id": s["id"], "name": s["name"], "active": s["active"],
            "tabs": s["tabs"].as_array().into_iter().flatten().map(|t| json!({ "id": t["id"], "name": t["name"], "active": t["active"] })).collect::<Vec<_>>() })).collect();
        Ok(json!({ "app": true, "window": true, "spaces": spaces, "suggested": suggested }))
    }

    /// POST /api/herdr-window: herdr's window opened, once it answers (a cold start takes a few seconds).
    pub(crate) fn herdr_window(&self) -> ApiResult {
        let app = self.herdr_app().ok_or_else(|| ApiError(404, "no_herdr_app".into()))?;
        if self.herdr_spaces().1.is_some() {
            return Ok(json!({ "window": true }));
        }
        #[cfg(target_os = "macos")]
        let started = if self.discover { proc::run(&crate::platform::macos::open_bin(), &["-b", "dev.herdr.app"], HC_WAIT).ok } else { false };
        #[cfg(not(target_os = "macos"))]
        let started = false;
        if !started {
            crate::open::spawn_detached(proc::command(&app)).map_err(|e| ApiError(500, e))?;
        }
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while std::time::Instant::now() < end {
            if self.herdr_spaces().1.is_some() {
                return Ok(json!({ "window": true }));
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err(ApiError(504, "herdr_window".into()))
    }

    /// Session `session` (`argv` in `cwd`) opened in herdr where `place` says: in herdr-core with no window, in a
    /// space's new tab, in a pane beside a tab's, in a new space of this machine; with no place (the API, a caller
    /// that didn't ask), a new tab in the space suggested, or with no window open, in herdr-core.
    pub(crate) fn herdr_open(&self, session: &str, cwd: &str, argv: &[String], place: Option<&Place>) -> Result<(), String> {
        let json_argv = Value::from(argv.to_vec()).to_string();
        let local = match place {
            Some(Place::Background) => None,
            _ => self.herdr_spaces().1,
        };
        if let (Some(app), Some(local)) = (self.herdr_app(), local) {
            let known = |id: &str| local.iter().any(|s| s["id"] == id);
            let has_tab = |id: &str| local.iter().flat_map(|s| s["tabs"].as_array().into_iter().flatten()).any(|t| t["id"] == id);
            let o = match place {
                Some(Place::Tab(tab)) if has_tab(tab) => {
                    let shown = run(&app, &["do", "tab.select", "--id", tab], HC_WAIT);
                    if !shown.ok {
                        return Err(herdr_app_error(&shown));
                    }
                    run(&app, &["do", "terminal.open", "--place", "right", "--folder", cwd, "--argv", &json_argv], HC_WAIT)
                }
                Some(Place::Space(Some(id))) if known(id) => run(&app, &["do", "tab.new", "--space", id, "--folder", cwd, "--argv", &json_argv], HC_WAIT),
                Some(Place::Tab(_) | Place::Space(Some(_))) => return Err("herdr_place_gone".into()),
                // A space of its own here (machine "" is this computer).
                Some(Place::Space(None)) => run(&app, &["do", "space.new", "--machine", "", "--folder", cwd, "--argv", &json_argv], HC_WAIT),
                _ => match self.herdr_suggest(session, cwd, &local) {
                    Some(id) => run(&app, &["do", "tab.new", "--space", &id, "--folder", cwd, "--argv", &json_argv], HC_WAIT),
                    None => run(&app, &["do", "space.new", "--machine", "", "--folder", cwd, "--argv", &json_argv], HC_WAIT),
                },
            };
            if !o.ok {
                return Err(herdr_app_error(&o));
            }
            self.herdr_front();
            return Ok(());
        }
        // A place in the window, with none open (it closed meanwhile): said, not put in the background instead.
        if matches!(place, Some(Place::Tab(_) | Place::Space(_))) {
            return Err("herdr_window".into());
        }
        let bin = self.hc().ok_or("no_hc")?;
        let mut args = vec!["run", "--bg", "--keep", "--no-parent", "--cwd", cwd, "--"];
        args.extend(argv.iter().map(String::as_str));
        let o = run(&bin, &args, HC_WAIT);
        if o.ok { Ok(()) } else { Err(o.err.trim().to_string()) }
    }

    /// The herdr terminal session `id` is running in, shown: its pane focused or, without one, over the tab
    /// (docs/decisions.md). The window is asked which first: for a terminal without a pane agent.focus may answer ok and
    /// show nothing. None when it runs in none.
    pub(crate) fn herdr_focus(&self, id: &str) -> Option<ApiResult> {
        let bin = self.hc()?;
        let t = terminals(&bin)?.into_iter().find(|t| t.noted_session() == Some(id) && t.label(PID) == Some(&t.pid.to_string()))?;
        let app = self.herdr_app()?;
        let show = if has_pane(&self.herdr_spaces().1.unwrap_or_default(), &t.addr) { "agent.focus" } else { "terminal.peek" };
        let o = run(&app, &["do", show, "--terminal", &t.addr], HC_WAIT);
        // Without the window app there's no window to show it in.
        if o.missing {
            return None;
        }
        if !o.ok {
            return Some(Err(ApiError(500, herdr_app_error(&o))));
        }
        self.herdr_front();
        Some(Ok(json!({ "focused": t.addr })))
    }

    /// The recovered terminal noted for session `id`, restored; None when there is none.
    pub(crate) fn herdr_resume(&self, id: &str) -> Option<ApiResult> {
        let bin = self.hc()?;
        let t = terminals(&bin)?.into_iter().find(|t| t.recovered() && t.noted_session() == Some(id))?;
        Some(self.restore_in(&bin, &t).map(|_| json!({ "restored": t.addr })).map_err(|e| ApiError(500, e)))
    }

    /// GET /api/herdr: the settings, the hc they lead to, whether it answers (asked only with the integration on), the
    /// sessions waiting in recovered terminals and whether Hangar is restoring them itself (docs/decisions.md):
    /// restoring on its own is on (the tick takes them, at the latest one tick away), or a restore is under way.
    pub(crate) fn herdr_status(&self) -> Value {
        let (on, bin) = (self.herdr_on(), self.hc_bin());
        let terms = bin.as_deref().filter(|_| on).and_then(terminals);
        let restorable: Vec<Value> = terms.iter().flatten().filter(|t| t.recovered()).map(|t| json!({ "terminal": t.addr, "session": t.noted_session() })).collect();
        let auto = self.herdr_auto();
        let restoring = !restorable.is_empty() && (self.restoring_on_its_own() || RESTORING.try_lock().is_err());
        json!({ "enabled": on, "auto": auto, "hcPath": self.herdr_meta(HC_PATH).unwrap_or_default(), "hc": bin,
            "available": terms.is_some(), "restorable": restorable, "restoring": restoring })
    }

    /// PATCH /api/herdr: { enabled?, auto?, hcPath? } ("" goes back to finding hc).
    pub(crate) fn set_herdr(&self, body: &Value) -> ApiResult {
        let flag = |k: &str| match &body[k] {
            Value::Null => Ok(None),
            Value::Bool(b) => Ok(Some(if *b { "1" } else { "0" })),
            _ => Err(ApiError(400, k.into())),
        };
        let (on, auto) = (flag("enabled")?, flag("auto")?);
        let path = match &body["hcPath"] {
            Value::Null => None,
            // A relative path (and "~", which nothing expands) would be looked up from wherever hc is called: the
            // SessionStart hook runs in the session's repository. has_root: on Windows a rooted "\tools\hc" isn't
            // looked up from there either.
            Value::String(s) if !s.trim().is_empty() && !Path::new(s.trim()).has_root() => return Err(ApiError(400, "hc_path_relative".into())),
            Value::String(s) => Some(s.trim().to_string()),
            _ => return Err(ApiError(400, "hcPath".into())),
        };
        {
            let db = self.db();
            for (k, v) in [(ON, on.map(str::to_string)), (AUTO, auto.map(str::to_string)), (HC_PATH, path)] {
                if let Some(v) = v {
                    db::set_meta(&db, k, &v)?;
                }
            }
        }
        // Off drops the notes now, not on the next tick (the lock above is released first: hc_bin reads meta), and the
        // SessionStart hooks that would write them again.
        if on == Some("0") {
            FORGOTTEN.store(true, Ordering::SeqCst);
            self.herdr_forget();
        }
        let hooked = || self.accounts_in(&self.db()).unwrap_or_default().into_iter().filter(|a| crate::hook::installed(&a.dir));
        if on == Some("0") {
            for a in hooked() {
                crate::hook::set(&a.dir, false, None)?;
            }
        } else if body["hcPath"].is_string() {
            // The hooks call the hc set here.
            let hc = self.herdr_hc_path();
            for a in hooked() {
                crate::hook::set(&a.dir, true, hc.as_deref())?;
            }
        }
        Ok(json!({ "ok": true }))
    }

    /// POST /api/restore-herdr: every recovered terminal, now.
    pub(crate) fn herdr_restore_all(&self) -> ApiResult {
        if !self.herdr_on() {
            return Err(ApiError(409, "herdr_off".into()));
        }
        let bin = self.hc().ok_or_else(|| ApiError(409, "no_hc".into()))?;
        let terms = terminals(&bin).ok_or_else(|| ApiError(409, "no_hc".into()))?;
        let (mut restored, mut failed) = (vec![], vec![]);
        for t in terms.iter().filter(|t| t.recovered()) {
            match self.restore_in(&bin, t) {
                Ok(()) => restored.push(json!({ "terminal": t.addr, "session": t.noted_session() })),
                Err(e) => failed.push(json!({ "terminal": t.addr, "session": t.noted_session(), "error": e })),
            }
        }
        Ok(json!({ "restored": restored, "failed": failed }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(pid: u32, fg: u32, labels: &[(&str, &str)]) -> Term {
        Term { addr: "t1".into(), pid, fg_pid: Some(fg), fg_name: "zsh".into(), fg_argv: vec!["zsh".into()], child: None, labels: labels.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
    }

    #[test]
    fn recovered_only_with_a_new_pid_at_the_prompt() {
        let id = "0b0e7c1a-1111-4222-8333-944445555666";
        assert!(term(20, 20, &[(SESSION, id), (PID, "10")]).recovered());
        assert!(!term(10, 10, &[(SESSION, id), (PID, "10")]).recovered(), "claude exited; same terminal program");
        let busy = Term { child: Some("ssh.exe".into()), ..term(20, 20, &[(SESSION, id), (PID, "10")]) };
        assert!(!busy.recovered(), "the shell in front but a program running under it (hc on Windows)");
        assert!(!term(20, 21, &[(SESSION, id), (PID, "10")]).recovered(), "something else runs in the new shell");
        assert!(!term(20, 20, &[(PID, "10")]).recovered());
        assert!(!term(20, 20, &[(SESSION, ""), (PID, "10")]).recovered());
    }

    #[test]
    fn a_pane_is_found_in_any_tab_of_any_space_by_its_whole_address() {
        let spaces = [json!({}), json!({ "tabs": [] }), json!({ "tabs": [{ "terminals": [] }, { "terminals": [{ "terminal": "t1" }, { "terminal": "t42" }] }] })];
        assert!(has_pane(&spaces, "t1"));
        assert!(has_pane(&spaces, "t42"));
        assert!(!has_pane(&spaces, "t4"));
        assert!(!has_pane(&[], "t1"));
    }

    #[test]
    fn shell_lines() {
        let argv = vec!["/A/hangar-resume".to_string(), "id".to_string(), "--config".to_string(), "/h/.claude-x".to_string()];
        assert_eq!(shell_line("zsh", "/w/it's", &argv).unwrap(), r"cd '/w/it'\''s' && '/A/hangar-resume' 'id' '--config' '/h/.claude-x'");
        assert_eq!(shell_line("-zsh", "/w", &argv[..2]).unwrap(), "cd '/w' && '/A/hangar-resume' 'id'");
        assert_eq!(shell_line(r"C:\x\pwsh.exe", r"C:\it's", &argv[..2]).unwrap(), r"Set-Location -LiteralPath 'C:\it''s'; & '/A/hangar-resume' 'id'");
        assert_eq!(shell_line("pwsh", "C:\\a\u{2018}b\u{2019}c\u{201A}d\u{201B}e", &argv[..1]).unwrap(),
            "Set-Location -LiteralPath 'C:\\a\u{2018}\u{2018}b\u{2019}\u{2019}c\u{201A}\u{201A}d\u{201B}\u{201B}e'; & '/A/hangar-resume'");
        assert!(shell_line("fish", "/w", &argv).is_none());
    }
}
