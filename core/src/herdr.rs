// Claude sessions in herdr-core (`hc`) terminals. They come back after the computer restarts through hc itself: the
// account's SessionStart hook tells the terminal how to bring the session back (osc7577.rs), and hc's recovery
// (`hc keep`) runs that again in the same terminal. Hangar types nothing into a terminal. It keeps a note on each
// terminal, in hc labels, of the session running in it (hangar.session) and the terminal's pid at the time
// (hangar.pid), to show a running session's terminal and to suggest where to open it; a note whose claude no longer
// runs there is dropped. Settings (in meta): the integration on or off (off drops the notes and leaves Resume opening
// a tab), and the hc to call.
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
const HC_PATH: &str = "herdr_hc";

/// The notes were dropped since the integration went off; the tick drops them once, then leaves hc alone.
static FORGOTTEN: AtomicBool = AtomicBool::new(false);
/// The accounts' hooks are still to be looked at: Hangar just opened, or hc didn't answer the last time.
static HOOKS_DUE: AtomicBool = AtomicBool::new(true);

pub(crate) struct Term {
    pub addr: String,
    pub pid: u32,
    labels: HashMap<String, String>,
}

impl Term {
    fn label(&self, k: &str) -> Option<&str> {
        self.labels.get(k).map(String::as_str).filter(|v| !v.is_empty())
    }
    fn noted_session(&self) -> Option<&str> {
        self.label(SESSION)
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
    Some(Term { addr: g["address"].as_str()?.to_string(), pid: g["pid"].as_u64()? as u32, labels })
}

/// This machine's live terminals. Another machine's (`machine/t7`) are its own Hangar's.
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

    /// Notes which session runs in which terminal, and drops the notes of claudes that no longer run there.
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
            } else if t.noted_session().is_some() || t.label(PID).is_some() {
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
            // Once per opening, not on each pass: hooks the person takes out by hand stay out until then. At login
            // Hangar can open before hc does, so it's tried until hc answers.
            if HOOKS_DUE.load(Ordering::SeqCst) {
                h.sync_hooks();
            }
            h.herdr_tick();
            std::thread::sleep(TICK);
        });
    }

    /// The session hooks follow the integration (docs/decisions.md): on, every account Hangar shows has them, as this
    /// Hangar writes them (an earlier install's had SessionStart alone, or another path to the helper), and a hidden
    /// one has none; off, none has them. With no hc answering nothing is written: there's no herdr to come back in.
    /// Looked at when Hangar opens, and when the switch, the hc path or an account changes. An account already as it
    /// should be is left alone: Claude Code writes the same settings.json. The first account that couldn't take them,
    /// as its error (the others are still done; each is logged).
    pub(crate) fn sync_hooks(&self) -> Option<ApiError> {
        // One at a time, each reading the settings inside: a pass that read "on" must not write after one that read "off".
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let on = self.herdr_on();
        let answers = on && self.hc().is_some_and(|bin| json_of(&bin, &["ls", "--json"]).is_some());
        HOOKS_DUE.store(on && !answers, Ordering::SeqCst);
        let hc = self.herdr_hc_path();
        let accounts = self.accounts_in(&self.db()).unwrap_or_default();
        let mut first = None;
        for a in accounts {
            let want = on && !a.hidden;
            let due = if want { answers && !crate::hook::current(&a.dir, hc.as_deref()) } else { crate::hook::installed(&a.dir) };
            if !due {
                continue;
            }
            if let Err(e) = crate::hook::set(&a.dir, want, hc.as_deref()) {
                eprintln!("hooks: {}: {}", a.dir.display(), e.1);
                first.get_or_insert(e);
            }
        }
        first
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

    /// GET /api/herdr: the settings, the hc they lead to, and whether it answers (asked only with the integration on).
    pub(crate) fn herdr_status(&self) -> Value {
        let (on, bin) = (self.herdr_on(), self.hc_bin());
        let available = on && bin.as_deref().and_then(|b| json_of(b, &["ls", "--json"])).is_some();
        json!({ "enabled": on, "hcPath": self.herdr_meta(HC_PATH).unwrap_or_default(), "hc": bin, "available": available })
    }

    /// PATCH /api/herdr: { enabled?, hcPath? } ("" goes back to finding hc).
    pub(crate) fn set_herdr(&self, body: &Value) -> ApiResult {
        let on = match &body["enabled"] {
            Value::Null => None,
            Value::Bool(b) => Some(if *b { "1" } else { "0" }),
            _ => return Err(ApiError(400, "enabled".into())),
        };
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
            for (k, v) in [(ON, on.map(str::to_string)), (HC_PATH, path)] {
                if let Some(v) = v {
                    db::set_meta(&db, k, &v)?;
                }
            }
        }
        // Off drops the notes now, not on the next tick (the lock above is released first: hc_bin reads meta).
        if on == Some("0") {
            FORGOTTEN.store(true, Ordering::SeqCst);
            self.herdr_forget();
        }
        // The accounts' hooks follow at once: on or off, and the hc they call. The setting stays either way; an
        // account that couldn't take them is said, and tried again when Hangar next opens.
        match self.sync_hooks() {
            Some(e) => Err(e),
            None => Ok(json!({ "ok": true })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_is_found_in_any_tab_of_any_space_by_its_whole_address() {
        let spaces = [json!({}), json!({ "tabs": [] }), json!({ "tabs": [{ "terminals": [] }, { "terminals": [{ "terminal": "t1" }, { "terminal": "t42" }] }] })];
        assert!(has_pane(&spaces, "t1"));
        assert!(has_pane(&spaces, "t42"));
        assert!(!has_pane(&spaces, "t4"));
        assert!(!has_pane(&[], "t1"));
    }
}
