// SQLite state. The schema matches the Node server's state.db exactly, so existing installs keep their data.
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
use std::collections::HashMap;

// transcript/activity/msg are derived caches: on a schema bump they are dropped and rebuilt from the jsonl files.
const SCHEMA: &str = "5";

pub fn open(path: &std::path::Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    // One transaction for the whole schema: each commit waits for the disk, and one per table took a new database about
    // a second on Windows, many times that with the disk busy. Immediate: another opener waits its turn.
    let db = Transaction::new_unchecked(&conn, TransactionBehavior::Immediate)?;
    // Every session is pending unless a state row says otherwise; priority null = not triaged yet.
    // done_by: 'user' | 'seed' (first-run 14-day cutoff) | 'suggestion' (confirmed by the user) | 'auto' (classifier, >= 0.90).
    db.execute_batch(
        "create table if not exists state (
          id text primary key, status text not null default 'todo', priority real,
          note text not null default '', done_at text, done_by text);
        create table if not exists meta (key text primary key, value text);
        create table if not exists account (
          dir text primary key, name text, color text, added integer not null default 0, hidden integer not null default 0);
        create table if not exists remote_log (at text not null, device text not null, method text not null, path text not null, status integer not null);
        create table if not exists remote_reads (device text primary key, last_at text not null, n integer not null);
        create table if not exists remote_denied (device text not null, method text not null, path text not null, status integer not null,
          last_at text not null, n integer not null, primary key (device, method, path, status));",
    )?;
    if get_meta(&db, "schema")?.as_deref() != Some(SCHEMA) {
        db.execute_batch("drop table if exists transcript; drop table if exists activity; drop table if exists msg;")?;
        set_meta(&db, "schema", SCHEMA)?;
    }
    db.execute_batch(
        "create table if not exists transcript (
          id text primary key, file text not null, offset integer not null, mtime real not null, size integer not null default 0,
          cwd text, branch text, agent_name text, ai_title text, first_prompt text, last_prompt text,
          first_at text, last_at text, last_prompt_at text, prompts integer not null default 0,
          tokens_in integer not null default 0, tokens_cache integer not null default 0, tokens_out integer not null default 0,
          last_msg text, last_in integer, last_cache integer, last_out integer);
        create table if not exists activity (id text not null, day text not null, n integer not null, primary key (id, day));
        create table if not exists msg (uuid text not null, id text not null, at text, primary key (uuid, id)) without rowid;
        create table if not exists verdict (
          id text primary key, offset integer not null, done integer not null, confidence real not null, evidence text, reason text,
          quoted integer not null, dismissed integer not null default 0, cost_usd real, at text not null, error text);",
    )?;
    db.commit()?;
    Ok(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A database file of its own, gone with it.
    struct File(std::path::PathBuf);
    impl File {
        fn new(name: &str) -> File {
            let f = std::env::temp_dir().join(format!("hangar-db-{name}-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&f);
            File(f)
        }
        /// How many transactions wrote to it: the change counter in SQLite's file header.
        fn commits(&self) -> u32 {
            u32::from_be_bytes(std::fs::read(&self.0).unwrap()[24..28].try_into().unwrap())
        }
    }
    impl Drop for File {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_new_database_is_one_commit_and_opening_it_again_none() {
        let f = File::new("new");
        drop(open(&f.0).unwrap());
        assert_eq!(f.commits(), 1);
        drop(open(&f.0).unwrap());
        assert_eq!(f.commits(), 1);
    }

    #[test]
    fn an_older_schema_drops_the_caches_and_keeps_the_state() {
        let f = File::new("old");
        let db = open(&f.0).unwrap();
        set_meta(&db, "schema", "4").unwrap();
        db.execute_batch("insert into state (id, note) values ('s', 'kept'); insert into activity values ('s', '2026-01-01', 3);").unwrap();
        drop(db);
        let db = open(&f.0).unwrap();
        assert_eq!(get_meta(&db, "schema").unwrap().as_deref(), Some(SCHEMA));
        assert_eq!(db.query_row("select note from state", [], |r| r.get::<_, String>(0)).unwrap(), "kept");
        assert_eq!(db.query_row("select count(*) from activity", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn several_open_a_new_database_at_once() {
        let f = File::new("race");
        std::thread::scope(|s| {
            let all: Vec<_> = (0..6).map(|_| s.spawn(|| open(&f.0).map(drop))).collect();
            all.into_iter().for_each(|t| t.join().unwrap().unwrap());
        });
        assert_eq!(f.commits(), 1);
    }
}

#[derive(Clone, Default)]
pub struct Transcript {
    pub id: String,
    pub file: String,
    pub offset: i64,
    pub mtime: f64,
    pub size: i64,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub agent_name: Option<String>,
    pub ai_title: Option<String>,
    pub first_prompt: Option<String>,
    pub last_prompt: Option<String>,
    pub first_at: Option<String>,
    pub last_at: Option<String>,
    /// When the human last sent a prompt; last_at also moves with the assistant's replies.
    pub last_prompt_at: Option<String>,
    pub prompts: i64,
    pub tokens_in: i64,
    pub tokens_cache: i64,
    pub tokens_out: i64,
    pub last_msg: Option<String>,
    pub last_in: i64,
    pub last_cache: i64,
    pub last_out: i64,
}

fn transcript(r: &Row) -> rusqlite::Result<Transcript> {
    Ok(Transcript {
        id: r.get("id")?,
        file: r.get("file")?,
        offset: r.get("offset")?,
        mtime: r.get("mtime")?,
        size: r.get("size")?,
        cwd: r.get("cwd")?,
        branch: r.get("branch")?,
        agent_name: r.get("agent_name")?,
        ai_title: r.get("ai_title")?,
        first_prompt: r.get("first_prompt")?,
        last_prompt: r.get("last_prompt")?,
        first_at: r.get("first_at")?,
        last_at: r.get("last_at")?,
        last_prompt_at: r.get("last_prompt_at")?,
        prompts: r.get("prompts")?,
        tokens_in: r.get("tokens_in")?,
        tokens_cache: r.get("tokens_cache")?,
        tokens_out: r.get("tokens_out")?,
        last_msg: r.get("last_msg")?,
        last_in: r.get::<_, Option<i64>>("last_in")?.unwrap_or(0),
        last_cache: r.get::<_, Option<i64>>("last_cache")?.unwrap_or(0),
        last_out: r.get::<_, Option<i64>>("last_out")?.unwrap_or(0),
    })
}

pub fn get_t(db: &Connection, id: &str) -> rusqlite::Result<Option<Transcript>> {
    db.query_row("select * from transcript where id = ?", [id], transcript).optional()
}

pub fn all_t(db: &Connection) -> rusqlite::Result<Vec<Transcript>> {
    db.prepare_cached("select * from transcript")?.query_map([], transcript)?.collect()
}

pub fn put_t(db: &Connection, t: &Transcript) -> rusqlite::Result<()> {
    db.prepare_cached(
        "insert or replace into transcript (id, file, offset, mtime, size, cwd, branch, agent_name, ai_title, first_prompt, last_prompt,
          first_at, last_at, last_prompt_at, prompts, tokens_in, tokens_cache, tokens_out, last_msg, last_in, last_cache, last_out)
        values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
    )?
    .execute(params![
        t.id, t.file, t.offset, t.mtime, t.size, t.cwd, t.branch, t.agent_name, t.ai_title, t.first_prompt, t.last_prompt,
        t.first_at, t.last_at, t.last_prompt_at, t.prompts, t.tokens_in, t.tokens_cache, t.tokens_out, t.last_msg, t.last_in, t.last_cache, t.last_out
    ])?;
    Ok(())
}

pub fn clear_activity(db: &Connection, id: &str) -> rusqlite::Result<()> {
    db.execute("delete from activity where id = ?", [id]).map(drop)
}

pub fn add_activity(db: &Connection, id: &str, day: &str, n: i64) -> rusqlite::Result<()> {
    db.prepare_cached("insert into activity values (?, ?, ?) on conflict (id, day) do update set n = n + excluded.n")?
        .execute(params![id, day, n])
        .map(drop)
}

pub fn activity_since(db: &Connection, day: &str) -> rusqlite::Result<Vec<(String, i64)>> {
    db.prepare("select day, sum(n) as n from activity where day >= ? group by day order by day")?
        .query_map([day], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
}

pub fn clear_msgs(db: &Connection, id: &str) -> rusqlite::Result<()> {
    db.execute("delete from msg where id = ?", [id]).map(drop)
}

/// The session's user messages: (uuid, timestamp).
pub fn add_msgs(db: &Connection, id: &str, msgs: &[(String, Option<String>)]) -> rusqlite::Result<()> {
    let mut insert = db.prepare_cached("insert or ignore into msg (uuid, id, at) values (?, ?, ?)")?;
    for (uuid, at) in msgs {
        insert.execute(params![uuid, id, at])?;
    }
    Ok(())
}

/// One conversation in several sessions: two sessions that share messages are the same conversation when one of them
/// stopped where the other went on (a copy with nothing of its own, or a continuation after compacting). A fork where
/// both kept going after the split is separate work. Families chain through such pairs; each session maps to its
/// family's smallest id.
pub fn families(db: &Connection) -> rusqlite::Result<HashMap<String, String>> {
    fn root(parent: &HashMap<String, String>, id: &str) -> String {
        let mut at = id;
        while let Some(next) = parent.get(at).filter(|n| *n != at) {
            at = next;
        }
        at.to_string()
    }
    let mut parent: HashMap<String, String> = HashMap::new();
    let mut pairs = db.prepare(
        "with pair as (select a.id as x, b.id as y, max(max(coalesce(a.at, ''), coalesce(b.at, ''))) as split from msg a join msg b on a.uuid = b.uuid and a.id < b.id group by a.id, b.id),
          tip as (select id, max(at) as at from msg group by id)
        select x, y from pair join tip tx on tx.id = pair.x join tip ty on ty.id = pair.y where tx.at <= pair.split or ty.at <= pair.split",
    )?;
    for row in pairs.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (x, y) = row?;
        parent.entry(x.clone()).or_insert_with(|| x.clone());
        parent.entry(y.clone()).or_insert_with(|| y.clone());
        let (a, b) = (root(&parent, &x), root(&parent, &y));
        if a != b {
            let (low, high) = if a < b { (a, b) } else { (b, a) };
            parent.insert(high, low);
        }
    }
    Ok(parent.keys().map(|k| (k.clone(), root(&parent, k))).collect())
}

#[derive(Clone)]
pub struct State {
    pub id: String,
    pub status: String,
    pub priority: Option<f64>,
    pub note: String,
    pub done_at: Option<String>,
    pub done_by: Option<String>,
}

fn state(r: &Row) -> rusqlite::Result<State> {
    Ok(State {
        id: r.get("id")?,
        status: r.get("status")?,
        priority: r.get("priority")?,
        note: r.get("note")?,
        done_at: r.get("done_at")?,
        done_by: r.get("done_by")?,
    })
}

pub fn get_s(db: &Connection, id: &str) -> rusqlite::Result<Option<State>> {
    db.query_row("select * from state where id = ?", [id], state).optional()
}

pub fn state_of(db: &Connection, id: &str) -> rusqlite::Result<State> {
    Ok(get_s(db, id)?.unwrap_or(State { id: id.into(), status: "todo".into(), priority: None, note: String::new(), done_at: None, done_by: None }))
}

pub fn pending(db: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(state_of(db, id)?.status != "done")
}

pub fn all_s(db: &Connection) -> rusqlite::Result<Vec<State>> {
    db.prepare("select * from state")?.query_map([], state)?.collect()
}

pub fn put_s(db: &Connection, s: &State) -> rusqlite::Result<()> {
    db.prepare_cached("insert or replace into state (id, status, priority, note, done_at, done_by) values (?, ?, ?, ?, ?, ?)")?
        .execute(params![s.id, s.status, s.priority, s.note, s.done_at, s.done_by])
        .map(drop)
}

pub fn set_priority(db: &Connection, id: &str, p: f64) -> rusqlite::Result<()> {
    db.prepare_cached("insert into state (id, priority) values (?, ?) on conflict(id) do update set priority = excluded.priority")?
        .execute(params![id, p])
        .map(drop)
}

#[derive(Clone)]
pub struct Verdict {
    pub id: String,
    pub offset: i64,
    pub done: bool,
    pub confidence: f64,
    pub evidence: String,
    pub reason: String,
    pub quoted: bool,
    pub dismissed: bool,
    pub cost_usd: Option<f64>,
    pub at: String,
    pub error: Option<String>,
}

fn verdict(r: &Row) -> rusqlite::Result<Verdict> {
    Ok(Verdict {
        id: r.get("id")?,
        offset: r.get("offset")?,
        done: r.get::<_, i64>("done")? != 0,
        confidence: r.get("confidence")?,
        evidence: r.get::<_, Option<String>>("evidence")?.unwrap_or_default(),
        reason: r.get::<_, Option<String>>("reason")?.unwrap_or_default(),
        quoted: r.get::<_, i64>("quoted")? != 0,
        dismissed: r.get::<_, i64>("dismissed")? != 0,
        cost_usd: r.get("cost_usd")?,
        at: r.get("at")?,
        error: r.get("error")?,
    })
}

pub fn get_v(db: &Connection, id: &str) -> rusqlite::Result<Option<Verdict>> {
    db.query_row("select * from verdict where id = ?", [id], verdict).optional()
}

pub fn all_v(db: &Connection) -> rusqlite::Result<Vec<Verdict>> {
    db.prepare("select * from verdict")?.query_map([], verdict)?.collect()
}

/// A new verdict always starts undismissed.
pub fn put_v(db: &Connection, v: &Verdict) -> rusqlite::Result<()> {
    db.execute(
        "insert or replace into verdict (id, offset, done, confidence, evidence, reason, quoted, dismissed, cost_usd, at, error)
        values (?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?)",
        params![v.id, v.offset, v.done as i64, v.confidence, v.evidence, v.reason, v.quoted as i64, v.cost_usd, v.at, v.error],
    )
    .map(drop)
}

pub fn dismiss_v(db: &Connection, id: &str) -> rusqlite::Result<()> {
    db.execute("update verdict set dismissed = 1 where id = ?", [id]).map(drop)
}

/// What the user set for an account: its name and color, and whether they added the folder by hand or hid it.
/// Accounts with no row keep their defaults.
#[derive(Clone, Default)]
pub struct Account {
    pub dir: String,
    pub name: Option<String>,
    pub color: Option<String>,
    pub added: bool,
    pub hidden: bool,
}

pub fn all_accounts(db: &Connection) -> rusqlite::Result<Vec<Account>> {
    db.prepare_cached("select * from account order by rowid")?
        .query_map([], |r| {
            Ok(Account { dir: r.get("dir")?, name: r.get("name")?, color: r.get("color")?, added: r.get::<_, i64>("added")? != 0, hidden: r.get::<_, i64>("hidden")? != 0 })
        })?
        .collect()
}

pub fn put_account(db: &Connection, a: &Account) -> rusqlite::Result<()> {
    // An upsert, not insert-or-replace: the rowid (the order accounts are listed in) survives a rename.
    db.prepare_cached(
        "insert into account (dir, name, color, added, hidden) values (?, ?, ?, ?, ?)
        on conflict (dir) do update set name = excluded.name, color = excluded.color, added = excluded.added, hidden = excluded.hidden",
    )?
        .execute(params![a.dir, a.name, a.color, a.added as i64, a.hidden as i64])
        .map(drop)
}

pub fn delete_account(db: &Connection, dir: &str) -> rusqlite::Result<()> {
    db.execute("delete from account where dir = ?", [dir]).map(drop)
}

pub fn get_meta(db: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("select value from meta where key = ?", [key], |r| r.get(0)).optional()
}

pub fn set_meta(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute("insert or replace into meta values (?, ?)", [key, value]).map(drop)
}
