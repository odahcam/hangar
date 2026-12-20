// What another of the account's machines may ask of this one. Remote control is a per-machine switch, off until the
// person turns it on here, and even then a paired device reaches only the session list and what acts on a session:
// adding or editing accounts, moving sessions between them and spending the classifier stay local. Every remote
// request is logged with the device that made it, and the log shows on this machine.
use crate::db;
use crate::{iso, now_ms, ApiError, ApiResult, Hangar, Reply};
use serde_json::{json, Value};

const SWITCH: &str = "remote_control";
/// Accepted changes kept in the log. Reads don't go in it (the remote UI lists sessions all the time and would push
/// out a resume within minutes) and neither do refusals: both are counted instead.
const LOG_KEEP: i64 = 500;
const PATH_MAX: usize = 120;

/// (method, action) a paired device may call; actions with an id take a session id, checked by the router.
pub(crate) const ALLOWED: &[(&str, &str)] = &[
    ("GET", "sessions"),
    ("GET", "accounts"),
    ("GET", "machine"),
    ("PATCH", "session"),
    ("POST", "order"),
    ("POST", "resume"),
    ("POST", "close"),
    ("POST", "dismiss-suggestion"),
    // Resume and herdr on that machine, from another (docs/decisions.md): its openers and herdr status are read,
    // its recovered terminals restored; their settings stay local.
    ("GET", "openers"),
    ("GET", "herdr"),
    ("POST", "restore-herdr"),
    // Where Resume opens a session in that machine's herdr, chosen from another (docs/decisions.md): its spaces and
    // tabs listed, its window opened.
    ("GET", "herdr-places"),
    ("POST", "herdr-window"),
];

pub(crate) fn allowed(method: &str, action: &str) -> bool {
    ALLOWED.contains(&(method, action))
}

impl Hangar {
    /// The API as a paired device sees it. `device` is the caller's device key, already authenticated by the
    /// device chain and the Noise session it came through.
    pub fn handle_remote(&self, device: &str, method: &str, path: &str, body: &str) -> Reply {
        let reply = match self.remote_allowed(method, path) {
            Ok(()) => {
                let mut r = self.handle(method, path, body);
                // A paired device sees whether herdr is there and what it lost, not this machine's paths.
                // Told by the same action as ALLOWED and the router (the first segment): /api/herdr/x answers the same.
                let action = path.strip_prefix("/api/").map(|p| p.split('/').next().unwrap_or(""));
                if method == "GET" && action == Some("herdr") && r.status < 400 {
                    r.body = json!({ "enabled": r.body["enabled"], "available": r.body["available"], "restorable": r.body["restorable"], "restoring": r.body["restoring"] });
                }
                r
            }
            Err(ApiError(status, error)) => Reply { status, body: json!({ "error": error }) },
        };
        if let Err(e) = self.log_remote(device, method, path, reply.status) {
            eprintln!("remote log: {e}");
        }
        reply
    }

    fn remote_allowed(&self, method: &str, path: &str) -> ApiResult<()> {
        if !self.remote_enabled() {
            return Err(ApiError(403, "remote_off".into()));
        }
        let action = path.strip_prefix("/api/").map(|p| p.split('/').next().unwrap_or(""));
        match action {
            Some(a) if allowed(method, a) => Ok(()),
            _ => Err(ApiError(403, "remote_forbidden".into())),
        }
    }

    pub(crate) fn remote_enabled(&self) -> bool {
        db::get_meta(&self.db(), SWITCH).ok().flatten().as_deref() == Some("on")
    }

    fn log_remote(&self, device: &str, method: &str, path: &str, status: u16) -> rusqlite::Result<()> {
        let db = self.db();
        let at = iso(now_ms());
        if method == "GET" && status < 400 {
            db.execute(
                "insert into remote_reads (device, last_at, n) values (?, ?, 1) on conflict (device) do update set last_at = excluded.last_at, n = n + 1",
                rusqlite::params![device, at],
            )?;
            return Ok(());
        }
        let path: String = path.chars().take(PATH_MAX).collect();
        // Refusals are counted per device, method, path and status: a flood of them can't push accepted changes out.
        if status >= 400 {
            db.execute(
                "insert into remote_denied (device, method, path, status, last_at, n) values (?, ?, ?, ?, ?, 1)
                 on conflict (device, method, path, status) do update set last_at = excluded.last_at, n = n + 1",
                rusqlite::params![device, method, path, status, at],
            )?;
            db.execute("delete from remote_denied where rowid not in (select rowid from remote_denied order by last_at desc limit ?)", [LOG_KEEP])?;
            return Ok(());
        }
        db.execute("insert into remote_log (at, device, method, path, status) values (?, ?, ?, ?, ?)", rusqlite::params![at, device, method, path, status])?;
        db.execute("delete from remote_log where rowid <= (select max(rowid) from remote_log) - ?", [LOG_KEEP])?;
        Ok(())
    }

    /// GET /api/remote: the switch, the latest remote changes and refusals, and each device's reads, for this
    /// machine's own UI.
    pub(crate) fn remote_status(&self) -> ApiResult {
        let db = self.db();
        let mut q = db.prepare("select at, device, method, path, status from remote_log order by rowid desc limit 50")?;
        let log: Vec<Value> = q
            .query_map([], |r| Ok(json!({ "at": r.get::<_, String>(0)?, "device": r.get::<_, String>(1)?, "method": r.get::<_, String>(2)?, "path": r.get::<_, String>(3)?, "status": r.get::<_, u16>(4)? })))?
            .collect::<Result<_, _>>()?;
        let mut q = db.prepare("select device, last_at, n from remote_reads order by last_at desc")?;
        let reads: Vec<Value> = q.query_map([], |r| Ok(json!({ "device": r.get::<_, String>(0)?, "at": r.get::<_, String>(1)?, "count": r.get::<_, i64>(2)? })))?.collect::<Result<_, _>>()?;
        let mut q = db.prepare("select device, method, path, status, last_at, n from remote_denied order by last_at desc limit 50")?;
        let denied: Vec<Value> = q
            .query_map([], |r| Ok(json!({ "device": r.get::<_, String>(0)?, "method": r.get::<_, String>(1)?, "path": r.get::<_, String>(2)?, "status": r.get::<_, u16>(3)?, "at": r.get::<_, String>(4)?, "count": r.get::<_, i64>(5)? })))?
            .collect::<Result<_, _>>()?;
        Ok(json!({ "enabled": db::get_meta(&db, SWITCH)?.as_deref() == Some("on"), "log": log, "reads": reads, "denied": denied }))
    }

    /// PATCH /api/remote {enabled}: local only, never reachable through handle_remote.
    pub(crate) fn set_remote(&self, body: &Value) -> ApiResult {
        let on = body["enabled"].as_bool().ok_or_else(|| ApiError(400, "enabled".into()))?;
        db::set_meta(&self.db(), SWITCH, if on { "on" } else { "off" })?;
        Ok(json!({ "ok": true }))
    }
}
