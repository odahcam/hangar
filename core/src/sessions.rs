// The session list and what the user does to sessions: status, notes, order, resume and close.
use crate::accounts;
use crate::db;
use crate::proc;
use crate::{iso, now_ms, ApiError, ApiResult, Hangar, UUID};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) struct Live {
    pub pid: u32,
    pub cwd: Option<String>,
    pub tty: Option<String>,
}

/// The config directory a transcript lives in: <dir>/projects/<slug>/<id>.jsonl.
pub(crate) fn config_dir(file: &Path) -> Option<&Path> {
    file.parent()?.parent().filter(|p| p.file_name().is_some_and(|n| n == "projects"))?.parent()
}

/// Claude Code names a project folder after its cwd, every non-alphanumeric turned into '-'. That can't be undone by
/// reading the name, so it is matched against the disk, entering only folders that fit. None unless exactly one fits.
fn cwd_from_project(file: &Path) -> Option<String> {
    let slug = file.parent()?.file_name()?.to_str()?;
    let (root, rest) = match slug.strip_prefix('-') {
        Some(rest) => ("/".to_string(), rest),
        None if slug.get(1..3) == Some("--") => (format!("{}:\\", &slug[..1]), &slug[3..]),
        None => return None,
    };
    let mut found = Vec::new();
    match_project(Path::new(&root), rest, &mut found);
    match found.as_slice() {
        [only] => Some(only.to_string_lossy().into()),
        _ => None,
    }
}

fn match_project(dir: &Path, rest: &str, found: &mut Vec<PathBuf>) {
    if rest.is_empty() {
        found.push(dir.to_path_buf());
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name: String = entry.file_name().to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let Some(after) = rest.strip_prefix(name.as_str()) else { continue };
        let next = if after.is_empty() { Some("") } else { after.strip_prefix('-') };
        if let Some(next) = next.filter(|_| entry.path().is_dir()) {
            match_project(&entry.path(), next, found);
        }
    }
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let (a, b) = (e.path(), to.join(e.file_name()));
        if e.file_type()?.is_dir() {
            copy_dir(&a, &b)?;
        } else {
            fs::copy(&a, &b)?;
        }
    }
    Ok(())
}

fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

/// Project label = cwd minus the directory every session shares (e.g. ~/Projects), keeping at least the last segment.
/// Returns the shared prefix's length in bytes; Windows paths split on either slash.
fn project_root(cwds: &[&str]) -> usize {
    let parts: Vec<Vec<&str>> = cwds.iter().map(|c| c.split(['/', '\\']).collect()).collect();
    let Some(first) = parts.first() else { return 0 };
    let max = parts.iter().map(Vec::len).min().unwrap_or(0).saturating_sub(1);
    let mut n = 0;
    while n < max && parts.iter().all(|p| p[n] == first[n]) {
        n += 1;
    }
    if n == 0 { 0 } else { first[..n].iter().map(|s| s.len()).sum::<usize>() + n - 1 }
}

impl Hangar {
    /// Sessions Claude Code registered in <claude>/sessions, in any account, whose process is still running.
    pub(crate) fn live_sessions(&self) -> HashMap<String, Live> {
        let mut live = HashMap::new();
        for f in self.dirs().iter().filter_map(|d| fs::read_dir(d.join("sessions")).ok()).flat_map(|d| d.flatten()) {
            if !f.file_name().to_string_lossy().ends_with(".json") {
                continue;
            }
            let Ok(s) = fs::read_to_string(f.path()).map_err(drop).and_then(|t| serde_json::from_str::<Value>(&t).map_err(drop)) else { continue };
            let (Some(pid), Some(id)) = (s["pid"].as_u64(), s["sessionId"].as_str()) else { continue };
            if !proc::alive(pid as u32) {
                continue;
            }
            live.insert(id.to_string(), Live { pid: pid as u32, cwd: s["cwd"].as_str().map(String::from), tty: None });
        }
        if !live.is_empty() {
            let ttys = self.platform.ttys(&live.values().map(|l| l.pid).collect::<Vec<_>>());
            for l in live.values_mut() {
                l.tty = ttys.get(&l.pid).cloned();
            }
        }
        live
    }

    pub(crate) fn list_sessions(&self) -> ApiResult<Vec<Value>> {
        let (states, verdicts, mut transcripts, copies, accounts, families) = {
            let db = self.db();
            let copies = self.scan_all(&db)?;
            (db::all_s(&db)?, db::all_v(&db)?, db::all_t(&db)?, copies, self.accounts_in(&db)?, db::families(&db)?)
        };
        let account_of = |file: &str| accounts.iter().find(|a| Path::new(file).starts_with(&a.dir));
        // A hidden account's sessions leave the list with it; one whose folder is no longer an account stays, unattributed.
        transcripts.retain(|t| !account_of(&t.file).is_some_and(|a| a.hidden));
        let mut family_size: HashMap<&str, usize> = HashMap::new();
        for f in transcripts.iter().filter_map(|t| families.get(&t.id)) {
            *family_size.entry(f.as_str()).or_default() += 1;
        }
        let (live, tabs) = std::thread::scope(|s| {
            let tabs = s.spawn(|| self.platform.tabs());
            (self.live_sessions(), tabs.join().unwrap_or_default())
        });
        let states: HashMap<_, _> = states.into_iter().map(|s| (s.id.clone(), s)).collect();
        let verdicts: HashMap<_, _> = verdicts.into_iter().map(|v| (v.id.clone(), v)).collect();
        let cwds: Vec<&str> = transcripts.iter().filter_map(|t| nonempty(&t.cwd)).collect();
        let root = project_root(&cwds);
        let caps = self.platform.caps();
        Ok(transcripts
            .iter()
            .map(|t| {
                let l = live.get(&t.id);
                let c = states.get(&t.id).cloned().unwrap_or_else(|| db::State {
                    id: t.id.clone(), status: "todo".into(), priority: None, note: String::new(), done_at: None, done_by: None,
                });
                let v = verdicts.get(&t.id).filter(|v| v.error.is_none());
                let verdict = v.map(|v| json!({ "confidence": v.confidence, "evidence": v.evidence, "reason": v.reason, "quoted": v.quoted }));
                // A suggestion is stale once the transcript grows past what was classified.
                let suggestion = match v {
                    Some(v) if v.done && !v.dismissed && v.offset == t.offset && c.status != "done" => verdict.clone(),
                    _ => None,
                };
                let tab_title = l.and_then(|l| l.tty.as_ref()).and_then(|tty| tabs.get(tty)).map(|t| t.title.as_str()).filter(|s| !s.is_empty());
                let first: Option<String> = nonempty(&t.first_prompt).map(|p| p.chars().take(80).collect());
                let title = nonempty(&t.agent_name).or(tab_title).or(nonempty(&t.ai_title)).or(first.as_deref()).unwrap_or(&t.id[..8]).to_string();
                let cwd = nonempty(&t.cwd).or(l.and_then(|l| nonempty(&l.cwd))).unwrap_or("");
                let project = if root > 0 { cwd.get(root + 1..).unwrap_or("") } else { cwd };
                // canFocus: Resume can bring this session's own tab forward (otherwise it would open a second copy).
                let live = l.map(|l| {
                    let mut o = json!({ "pid": l.pid, "canFocus": caps.focus && l.tty.is_some() });
                    // Where the terminal has no tabs to list, the handle is no tty to show (Windows: the pid).
                    if let Some(tty) = l.tty.as_ref().filter(|_| caps.tabs) {
                        o["tty"] = json!(tty);
                    }
                    o
                });
                let also_in: Vec<&str> = copies.get(&t.id).into_iter().flatten().filter_map(|f| account_of(&f.to_string_lossy())).map(|a| a.key.as_str()).collect();
                json!({
                    "id": t.id,
                    "account": account_of(&t.file).map(|a| a.key.as_str()),
                    "alsoIn": also_in,
                    "family": families.get(&t.id).filter(|f| family_size[f.as_str()] > 1),
                    "title": title,
                    "aiTitle": t.ai_title,
                    "project": project,
                    "cwd": if cwd.is_empty() { Value::Null } else { json!(cwd) },
                    "branch": t.branch,
                    "firstPrompt": t.first_prompt,
                    "lastPrompt": t.last_prompt,
                    "firstAt": t.first_at,
                    "lastAt": t.last_at,
                    "lastPromptAt": t.last_prompt_at,
                    "prompts": t.prompts,
                    "tokensIn": t.tokens_in,
                    "tokensCache": t.tokens_cache,
                    "tokensOut": t.tokens_out,
                    "size": t.size,
                    "mtime": t.mtime,
                    "transcript": Path::new(&t.file).exists(),
                    "backedUp": self.backup_dir.join(format!("{}.jsonl", t.id)).exists(),
                    "live": live,
                    "status": c.status,
                    "priority": c.priority,
                    "note": c.note,
                    "doneAt": c.done_at,
                    "doneBy": c.done_by,
                    "suggestion": suggestion,
                    "autoVerdict": if c.done_by.as_deref() == Some("auto") { verdict } else { None },
                })
            })
            .collect())
    }

    // Idle = the terminal reports nothing but the login shell running; exiting the shell lets it close the tab.
    pub(crate) fn close_idle_tabs(&self) -> Value {
        let idle: Vec<String> = self.platform.tabs().into_iter().filter(|(_, t)| !t.busy).map(|(tty, _)| tty).collect();
        for tty in &idle {
            self.platform.exit_tab(tty, true);
        }
        json!({ "closed": idle.len() })
    }

    /// POST /api/resume/<id> { opener?, herdr? }: a running session's terminal brought forward; else the session opened,
    /// with the opener asked for (open.rs), or back in the herdr terminal that lost it, or with the default opener; in
    /// herdr, where `herdr` says (herdr::Place).
    pub(crate) fn resume(&self, id: &str, body: &Value) -> ApiResult {
        db::get_t(&self.db(), id)?.ok_or_else(|| ApiError(404, "unknown_session".into()))?;
        let opener = match &body["opener"] {
            Value::Null => None,
            Value::String(s) => Some(s.as_str()),
            _ => return Err(ApiError(400, "opener".into())),
        };
        let place = crate::herdr::Place::parse(&body["herdr"])?;
        let live = self.live_sessions().remove(id);
        if let Some(tty) = live.as_ref().and_then(|l| l.tty.as_ref()) {
            if self.platform.focus(tty) {
                return Ok(json!({ "focused": tty }));
            }
        }
        // Running in a herdr terminal: that one is shown (a terminal app's tab list doesn't have it).
        if let Some(l) = live.as_ref() {
            if let Some(r) = self.herdr_focus(id) {
                return r;
            }
            // In another terminal app: shown there, or said to be open; never a second copy.
            if let Some(r) = self.focus_in_app(l.pid, l.tty.as_deref()) {
                return r;
            }
        }
        // Resuming a session that is still running elsewhere would fork it; only a tab we can't find any more is reopened,
        // and only a terminal that lists its tabs can tell it is gone.
        let caps = self.platform.caps();
        if live.is_some() && !(caps.focus && caps.tabs) {
            return Err(ApiError(409, "already_open".into()));
        }
        // A herdr terminal that lost this session to a restart gets it back in place, in its own pane, unless another
        // opener was asked for.
        if live.is_none() && opener.is_none() {
            if let Some(r) = self.herdr_resume(id) {
                return r;
            }
        }
        let (cwd, argv) = self.resume_line(id)?;
        self.open_with(opener, id, &cwd, &argv, place.as_ref())?;
        Ok(json!({ "opened": true }))
    }

    /// The folder and command line that resume session `id` (see resume.rs), its transcript put back from the backup
    /// when it is gone.
    pub(crate) fn resume_line(&self, id: &str) -> ApiResult<(String, Vec<String>)> {
        let t = db::get_t(&self.db(), id)?.ok_or_else(|| ApiError(404, "unknown_session".into()))?;
        let live = self.live_sessions().remove(id);
        let saved = self.backup_dir.join(format!("{id}.jsonl"));
        let file = Path::new(&t.file);
        if !file.exists() && saved.exists() {
            if let Some(dir) = file.parent() {
                let _ = fs::create_dir_all(dir);
            }
            let _ = fs::copy(&saved, file);
        }
        // claude --resume looks for the session under the project folder named after where it runs, which is where the
        // session started: the transcript's last cwd (a session that cd'd elsewhere) would find nothing. The folder
        // whose name is the transcript's project folder wins, else the one that folder decodes to; a transcript with
        // no message yet records no cwd. Opening somewhere else would have Claude Code ask to trust it.
        let slug = |p: &str| p.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
        let project = file.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).unwrap_or("");
        let seen: Vec<String> = [nonempty(&t.cwd), live.as_ref().and_then(|l| nonempty(&l.cwd))].into_iter().flatten().map(String::from).collect();
        let cwd = seen.iter().find(|c| slug(c) == project).cloned()
            .or_else(|| cwd_from_project(file))
            .or_else(|| seen.first().cloned())
            .ok_or_else(|| ApiError(409, "folder_unknown".into()))?;
        let config = config_dir(file).filter(|d| !accounts::is_default(d));
        // The cwd comes verbatim from the transcript and both paths are typed into a terminal: quoting stops the shell,
        // not the tty's line discipline, which acts on control bytes (^C, ^D, ^U, ESC) before the shell sees them.
        // has_root, not is_absolute: on Windows a rooted "/work" is still not relative.
        let typable = |p: &str| !p.chars().any(|c| c < ' ' || c == '\u{7f}');
        if !Path::new(&cwd).has_root() || !typable(&cwd) || config.as_ref().is_some_and(|d| !typable(&d.to_string_lossy())) {
            return Err(ApiError(409, "unsupported_path".into()));
        }
        if !crate::resume::valid_id(id) {
            return Err(ApiError(409, "unsupported_id".into()));
        }
        let argv = crate::resume::argv(id, config).ok_or_else(|| ApiError(500, "no_resume_helper".into()))?;
        Ok((cwd, argv))
    }

    /// Copies a session into another account: its transcript, its subagent/tool-result folder, file history and
    /// session env, all keyed by the same id, so notes, status and order stay with it. `remove` deletes the source
    /// afterwards. A running session is refused (it keeps writing where it started), and so is a target whose copy
    /// has moved on since: that would throw away its newer turns.
    pub(crate) fn transfer(&self, id: &str, body: &Value) -> ApiResult {
        let to = body["to"].as_str().ok_or_else(|| ApiError(400, "to".into()))?;
        let remove = body["remove"].as_bool().unwrap_or(false);
        let db = self.db();
        let t = db::get_t(&db, id)?.ok_or_else(|| ApiError(404, "unknown_session".into()))?;
        let target = self.accounts_in(&db)?.into_iter().find(|a| a.key == accounts::key(Path::new(to)) && !a.hidden).ok_or_else(|| ApiError(400, "unknown_account".into()))?;
        let file = PathBuf::from(&t.file);
        let source = config_dir(&file).ok_or_else(|| ApiError(500, "unknown_layout".into()))?;
        if accounts::key(source) == target.key {
            return Err(ApiError(400, "same_account".into()));
        }
        drop(db);
        if self.live_sessions().contains_key(id) {
            return Err(ApiError(409, "open".into()));
        }
        let saved = self.backup_dir.join(format!("{id}.jsonl"));
        let from = if file.exists() { file.clone() } else if saved.exists() { saved } else { return Err(ApiError(410, "transcript_gone".into())) };
        let slug = file.parent().and_then(Path::file_name).ok_or_else(|| ApiError(500, "unknown_layout".into()))?;
        let dest_dir = target.dir.join("projects").join(slug);
        let dest = dest_dir.join(format!("{id}.jsonl"));
        let mtime = |p: &Path| fs::metadata(p).map_or(0.0, |m| crate::scan::mtime_ms(&m));
        if dest.exists() && mtime(&dest) > mtime(&from) {
            return Err(ApiError(409, "newer_in_target".into()));
        }
        let io = |e: std::io::Error| ApiError(500, e.to_string());
        fs::create_dir_all(&dest_dir).map_err(io)?;
        fs::copy(&from, &dest).map_err(io)?;
        let src_dir = file.parent().unwrap();
        let extras = [(src_dir.join(id), dest_dir.join(id)), (source.join("file-history").join(id), target.dir.join("file-history").join(id)),
            (source.join("session-env").join(id), target.dir.join("session-env").join(id))];
        for (a, b) in &extras {
            if a.is_dir() {
                copy_dir(a, b).map_err(io)?;
            }
        }
        // The copy is the session from now on, even where its mtime ties with the source (see scan_all).
        let db = self.db();
        if let (Some(mut row), Ok(meta)) = (db::get_t(&db, id)?, fs::metadata(&dest)) {
            (row.file, row.mtime) = (dest.to_string_lossy().into(), crate::scan::mtime_ms(&meta));
            db::put_t(&db, &row)?;
        }
        if remove {
            let _ = fs::remove_file(&file);
            for (a, _) in &extras {
                let _ = fs::remove_dir_all(a);
            }
        }
        Ok(json!({ "account": target.key, "removed": remove }))
    }

    pub(crate) fn close(&self, id: &str) -> ApiResult {
        let Some(live) = self.live_sessions().remove(id) else { return Ok(json!({ "closed": false, "reason": "not_running" })) };
        self.backup(&self.db(), id)?;
        proc::terminate(live.pid);
        for _ in 0..50 {
            if !proc::alive(live.pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // On Windows a session still there after Ctrl+Break is ended outright.
        #[cfg(windows)]
        if proc::alive(live.pid) {
            proc::kill(live.pid);
        }
        if let Some(tty) = &live.tty {
            self.platform.exit_tab(tty, false);
        }
        Ok(json!({ "closed": true }))
    }

    pub(crate) fn update_state(&self, id: &str, body: &Value) -> ApiResult<()> {
        let db = self.db();
        if db::get_t(&db, id)?.is_none() {
            return Err(ApiError(404, "unknown_session".into()));
        }
        let mut next = db::state_of(&db, id)?;
        if let Some(status) = body["status"].as_str().filter(|s| ["todo", "doing", "done"].contains(s)) {
            let done = status == "done";
            next.status = status.into();
            next.done_at = done.then(|| iso(now_ms()));
            next.done_by = done.then(|| if body["via"] == "suggestion" { "suggestion" } else { "user" }.into());
        }
        if let Some(note) = body["note"].as_str() {
            next.note = note.into();
        }
        db::put_s(&db, &next)?;
        if next.status != "done" {
            self.backup(&db, id)?;
        }
        Ok(())
    }

    // Reordering rewrites the whole pending order at once, so untriaged and triaged rows never interleave ambiguously.
    pub(crate) fn set_order(&self, ids: &Value) -> ApiResult<()> {
        let bad = || ApiError(400, "ids".into());
        let ids: Vec<&str> = ids.as_array().ok_or_else(bad)?.iter().map(|v| v.as_str().filter(|id| UUID.is_match(id)).ok_or_else(bad)).collect::<Result<_, _>>()?;
        let mut db = self.db();
        let tx = db.transaction()?;
        for (i, id) in ids.iter().enumerate() {
            db::set_priority(&tx, id, (i as f64 + 1.0) * 10.0)?;
        }
        tx.commit()?;
        Ok(())
    }
}
