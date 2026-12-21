// Accounts: one per Claude Code config directory. ~/.claude is the default account (Claude Code keeps its .claude.json
// in the home folder for it); any other directory is used through CLAUDE_CONFIG_DIR, which moves .claude.json inside it.
// They are found as ~/.claude and ~/.claude-* folders that have a projects folder, plus folders added by hand; the
// name, color and whether it is hidden are the user's (db::Account).
use crate::db::{self, Account};
use crate::{home, ApiError, ApiResult, Hangar};
use regex::Regex;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

// Distinct in light and dark; assigned in listing order until the user picks a color.
const PALETTE: [&str; 6] = ["#2b7bd6", "#b7791f", "#8a4fbf", "#14866a", "#c2410c", "#5b6b7a"];
static COLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9a-fA-F]{6}$").unwrap());

pub(crate) struct Acct {
    pub dir: PathBuf,
    /// The directory as stored and sent to the UI: no trailing separator.
    pub key: String,
    pub name: String,
    pub color: String,
    pub added: bool,
    pub hidden: bool,
}

pub(crate) fn key(dir: &Path) -> String {
    dir.to_string_lossy().trim_end_matches(['/', '\\']).to_string()
}

pub(crate) fn is_default(dir: &Path) -> bool {
    key(dir) == key(&home().join(".claude"))
}

/// Claude Code deletes an account's transcripts once they are older than its settings.json cleanupPeriodDays.
pub(crate) const DEFAULT_CLEANUP_DAYS: u64 = 30;

/// The account's cleanupPeriodDays, if its settings.json sets one.
pub(crate) fn cleanup_days(dir: &Path) -> Option<u64> {
    let text = fs::read_to_string(dir.join("settings.json")).ok()?;
    serde_json::from_str::<Value>(&text).ok()?["cleanupPeriodDays"].as_u64()
}

/// Sets cleanupPeriodDays (None removes it, back to Claude Code's default).
fn set_cleanup_days(dir: &Path, days: Option<u64>) -> ApiResult<()> {
    edit_settings(dir, |obj| {
        match days {
            Some(d) => obj.insert("cleanupPeriodDays".into(), json!(d)),
            None => obj.remove("cleanupPeriodDays"),
        };
    })
}

/// Changes the account's settings.json through `f`, keeping every other setting as it was. An unreadable settings.json
/// is left alone rather than replaced.
pub(crate) fn edit_settings(dir: &Path, f: impl FnOnce(&mut serde_json::Map<String, Value>)) -> ApiResult<()> {
    let path = dir.join("settings.json");
    let mut settings = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Value>(&text).ok().filter(Value::is_object).ok_or_else(|| ApiError(409, "settings_unreadable".into()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(ApiError(500, e.to_string())),
    };
    f(settings.as_object_mut().unwrap());
    let io = |e: std::io::Error| ApiError(500, e.to_string());
    // A symlinked settings.json (dotfiles) stays a link: the file it points to is the one replaced.
    let path = fs::canonicalize(&path).unwrap_or(path);
    // Written beside it and renamed over it, so Claude Code never reads half a file.
    let tmp = path.with_file_name("settings.json.hangar-tmp");
    let text = serde_json::to_string_pretty(&settings).unwrap() + "\n";
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        // The file keeps its mode (it may hold tokens in env); a new one is the owner's alone.
        let mode = fs::metadata(&path).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o600);
        let _ = fs::remove_file(&tmp);
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(io)?;
        file.write_all(text.as_bytes()).map_err(io)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)).map_err(io)?;
    }
    #[cfg(not(unix))]
    fs::write(&tmp, text).map_err(io)?;
    fs::rename(&tmp, &path).map_err(io)
}

// ~/.claude → "claude", ~/.claude-work → "work", anything else → its folder name.
fn default_name(dir: &Path) -> String {
    let base = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| key(dir));
    let base = base.trim_start_matches('.');
    base.strip_prefix("claude-").filter(|s| !s.is_empty()).unwrap_or(base).to_string()
}

impl Hangar {
    fn found_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = self.claude_dirs.clone();
        if self.discover {
            let mut found: Vec<PathBuf> = fs::read_dir(home())
                .map(|d| {
                    d.flatten()
                        .filter(|e| e.file_name().to_str().is_some_and(|n| n == ".claude" || n.starts_with(".claude-")))
                        .map(|e| e.path())
                        .filter(|p| p.join("projects").is_dir())
                        .collect()
                })
                .unwrap_or_default();
            // ".claude" sorts before ".claude-*": the default account comes first.
            found.sort();
            dirs.extend(found);
        }
        let mut seen = std::collections::HashSet::new();
        dirs.retain(|d| seen.insert(key(d)));
        dirs
    }

    pub(crate) fn accounts_in(&self, db: &Connection) -> rusqlite::Result<Vec<Acct>> {
        let rows = db::all_accounts(db)?;
        let mut dirs = self.found_dirs();
        for r in rows.iter().filter(|r| r.added) {
            if !dirs.iter().any(|d| key(d) == r.dir) {
                dirs.push(PathBuf::from(&r.dir));
            }
        }
        Ok(dirs
            .into_iter()
            .enumerate()
            .map(|(i, dir)| {
                let k = key(&dir);
                let r = rows.iter().find(|r| r.dir == k);
                Acct {
                    name: r.and_then(|r| r.name.clone()).unwrap_or_else(|| default_name(&dir)),
                    color: r.and_then(|r| r.color.clone()).unwrap_or_else(|| PALETTE[i % PALETTE.len()].into()),
                    added: r.is_some_and(|r| r.added),
                    hidden: r.is_some_and(|r| r.hidden),
                    key: k,
                    dir,
                }
            })
            .collect())
    }

    /// The config directories Hangar reads: every account that isn't hidden.
    pub(crate) fn dirs_in(&self, db: &Connection) -> Vec<PathBuf> {
        self.accounts_in(db).unwrap_or_default().into_iter().filter(|a| !a.hidden).map(|a| a.dir).collect()
    }

    pub(crate) fn dirs(&self) -> Vec<PathBuf> {
        self.dirs_in(&self.db())
    }

    pub(crate) fn list_accounts(&self) -> ApiResult<Vec<Value>> {
        Ok(self
            .accounts_in(&self.db())?
            .into_iter()
            .map(|a| {
                let cleanup = cleanup_days(&a.dir);
                json!({ "dir": a.key, "name": a.name, "color": a.color, "default": is_default(&a.dir), "added": a.added, "hidden": a.hidden,
                    "cleanupDays": cleanup.unwrap_or(DEFAULT_CLEANUP_DAYS), "cleanupSet": cleanup.is_some(),
                    "sessionStartHook": crate::hook::installed(&a.dir) })
            })
            .collect())
    }

    fn account_row(&self, db: &Connection, body: &Value) -> ApiResult<Account> {
        let dir = body["dir"].as_str().map(|d| key(Path::new(d))).ok_or_else(|| ApiError(400, "dir".into()))?;
        if !self.accounts_in(db)?.iter().any(|a| a.key == dir) {
            return Err(ApiError(404, "unknown_account".into()));
        }
        Ok(db::all_accounts(db)?.into_iter().find(|r| r.dir == dir).unwrap_or(Account { dir, ..Default::default() }))
    }

    /// A folder added by hand: any Claude Code config directory, wherever it lives. Adding a hidden one shows it again.
    pub(crate) fn add_account(&self, body: &Value) -> ApiResult {
        let dir = body["dir"].as_str().map(str::trim).filter(|d| !d.is_empty()).ok_or_else(|| ApiError(400, "dir".into()))?;
        let dir = match dir.strip_prefix("~") {
            Some(rest) => home().join(rest.trim_start_matches(['/', '\\'])),
            None => PathBuf::from(dir),
        };
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(ApiError(400, "not_a_folder".into()));
        }
        let db = self.db();
        let k = key(&dir);
        let mut row = db::all_accounts(&db)?.into_iter().find(|r| r.dir == k).unwrap_or(Account { dir: k.clone(), ..Default::default() });
        if !self.found_dirs().iter().any(|d| key(d) == k) {
            row.added = true;
        }
        row.hidden = false;
        db::put_account(&db, &row)?;
        drop(db);
        // With the herdr integration on it gets the session hooks, as every account shown does.
        self.sync_hooks();
        Ok(json!({ "dir": k }))
    }

    pub(crate) fn update_account(&self, body: &Value) -> ApiResult {
        let db = self.db();
        let mut row = self.account_row(&db, body)?;
        if let Some(name) = body["name"].as_str() {
            row.name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
        }
        if let Some(color) = body["color"].as_str() {
            if !COLOR.is_match(color) {
                return Err(ApiError(400, "color".into()));
            }
            row.color = Some(color.to_lowercase());
        }
        if let Some(hidden) = body["hidden"].as_bool() {
            row.hidden = hidden;
        }
        // cleanupDays lives in the account's own settings.json, where Claude Code reads it; null removes it.
        if let Some(days) = body.get("cleanupDays") {
            let days = match days {
                Value::Null => None,
                d => Some(d.as_u64().filter(|d| *d >= 1).ok_or_else(|| ApiError(400, "cleanup_days".into()))?),
            };
            set_cleanup_days(Path::new(&row.dir), days)?;
        }
        db::put_account(&db, &row)?;
        drop(db);
        // Hidden, its session hooks go; shown again, they come back.
        if body["hidden"].is_boolean() {
            self.sync_hooks();
        }
        Ok(json!({ "ok": true }))
    }

    /// A folder added by hand is forgotten; one Hangar found on its own can't be, so it is hidden instead.
    pub(crate) fn remove_account(&self, body: &Value) -> ApiResult {
        let db = self.db();
        let mut row = self.account_row(&db, body)?;
        // Its session hooks go too: forgotten, no later look at the accounts would find them.
        if row.added {
            db::delete_account(&db, &row.dir)?;
            drop(db);
            let dir = Path::new(&row.dir);
            if crate::hook::installed(dir) {
                if let Err(e) = crate::hook::set(dir, false, None) {
                    eprintln!("hooks: {}: {}", row.dir, e.1);
                }
            }
            return Ok(json!({ "removed": true }));
        }
        row.hidden = true;
        db::put_account(&db, &row)?;
        drop(db);
        self.sync_hooks();
        Ok(json!({ "hidden": true }))
    }
}
