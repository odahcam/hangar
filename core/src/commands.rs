// Every Hangar control as a command: one table (COMMANDS) that the parser, the help and the routing (cli.rs) all read.
// A new API route, body field or menu item needs its line here, or a declared exception: debug builds refuse a route
// or field with none (see `uncovered`, called by Hangar::handle), the app's menus refuse an item with none (`menu`),
// and the tests below read the router's source.
use crate::{remote, UUID};
use serde_json::{json, Map, Value};

/// What a command does in the running app.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Call {
    /// An API route: method and action (with `Into::Path`, the argument follows it).
    Api(&'static str, &'static str),
    /// Something of the desktop app outside the API: its window, its page, quitting (App::act, cli.rs).
    App(&'static str),
    /// The account's machines, with their names (cli.rs).
    Machines,
    /// A pairing code, and the wait for the machine that joins with it (cli.rs).
    Offer,
    /// Joining with the code on stdin, and the wait for the answer (cli.rs).
    Join,
}

#[derive(Clone, Copy, PartialEq)]
enum Into {
    Path,
    Body(&'static str),
    /// Every remaining word, as an array.
    List(&'static str),
    /// What an app action works on.
    Value,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    /// A session id.
    Session,
    /// Present or not; true in the body.
    Switch,
    OnOff,
    One(&'static [&'static str]),
    /// A number of days, or "default" (null in the body).
    Days,
    /// Where in herdr (herdr::Place).
    Place,
}

struct Arg {
    /// "--name" for an option, anything else for a positional word.
    name: &'static str,
    kind: Kind,
    to: Into,
    required: bool,
    about: &'static str,
    /// What the person has to agree to when the option is given (with that value, if one is named).
    confirm: Option<(Option<&'static str>, &'static str)>,
}

impl Arg {
    const fn required(mut self) -> Arg {
        self.required = true;
        self
    }

    const fn confirm(mut self, value: Option<&'static str>, why: &'static str) -> Arg {
        self.confirm = Some((value, why));
        self
    }

    fn option(&self) -> bool {
        self.name.starts_with("--")
    }

    /// The values it takes, for the help.
    fn values(&self) -> String {
        match self.kind {
            Kind::Text => "TEXT".into(),
            Kind::Session => "SESSION_ID".into(),
            Kind::Switch => String::new(),
            Kind::OnOff => "on|off".into(),
            Kind::One(v) => v.join("|"),
            Kind::Days => "DAYS|default".into(),
            Kind::Place => "background|new-space|space:ID|tab:ID".into(),
        }
    }

    fn value(&self, s: &str) -> Result<Value, String> {
        let bad = || format!("{}: expected {}, not {s:?}", self.name, self.values());
        Ok(match self.kind {
            Kind::Text => json!(s),
            Kind::Session if UUID.is_match(s) => json!(s),
            Kind::Switch => json!(true),
            Kind::OnOff if s == "on" || s == "off" => json!(s == "on"),
            Kind::One(v) if v.contains(&s) => json!(s),
            Kind::Days if s == "default" => Value::Null,
            Kind::Days => json!(s.parse::<u64>().ok().filter(|n| *n >= 1).ok_or_else(bad)?),
            Kind::Place => match s.split_once(':') {
                None if s == "background" => json!(s),
                None if s == "new-space" => json!({ "space": null }),
                Some(("space", id)) if !id.is_empty() => json!({ "space": id }),
                Some(("tab", id)) if !id.is_empty() => json!({ "tab": id }),
                _ => return Err(bad()),
            },
            _ => return Err(bad()),
        })
    }
}

const fn arg(name: &'static str, kind: Kind, to: Into, about: &'static str) -> Arg {
    Arg { name, kind, to, required: false, about, confirm: None }
}

const fn field(name: &'static str, kind: Kind, body: &'static str, about: &'static str) -> Arg {
    arg(name, kind, Into::Body(body), about)
}

const SESSION: Arg = arg("id", Kind::Session, Into::Path, "the session").required();

pub(crate) struct Command {
    /// "group verb".
    pub name: &'static str,
    pub about: &'static str,
    pub call: Call,
    args: &'static [Arg],
    /// Body fields the command always sends.
    fixed: &'static [(&'static str, &'static str)],
    /// What the person has to agree to before it runs: it refuses without --yes.
    confirm: Option<&'static str>,
    /// What is read from stdin: a secret, which never goes in an argument.
    pub stdin: Option<&'static str>,
}

impl Command {
    const fn confirm(mut self, why: &'static str) -> Command {
        self.confirm = Some(why);
        self
    }

    const fn fixed(mut self, fields: &'static [(&'static str, &'static str)]) -> Command {
        self.fixed = fields;
        self
    }

    const fn stdin(mut self, what: &'static str) -> Command {
        self.stdin = Some(what);
        self
    }

    /// The API route it covers.
    fn route(&self) -> Option<(&'static str, &'static str)> {
        match self.call {
            Call::Api(m, a) => Some((m, a)),
            Call::App(_) => None,
            Call::Machines => Some(("GET", "cloud")),
            Call::Offer => Some(("POST", "cloud/offer")),
            Call::Join => Some(("POST", "cloud/join")),
        }
    }

    /// Another machine of the account may be asked for it: what remote.rs lets a paired device call, nothing more.
    fn remote(&self) -> bool {
        matches!(self.call, Call::Api(m, a) if remote::allowed(m, a))
    }

    fn asks(&self) -> bool {
        self.confirm.is_some() || self.args.iter().any(|a| a.confirm.is_some())
    }

    fn usage(&self) -> String {
        let mut s = self.name.to_string();
        for a in self.args {
            let v = a.values();
            let one = match (a.option(), v.is_empty()) {
                (true, true) => a.name.to_string(),
                (true, false) => format!("{} {v}", a.name),
                (false, _) if matches!(a.to, Into::List(_)) => format!("<{}>...", a.name),
                (false, _) => format!("<{}>", a.name),
            };
            s += &if a.required { format!(" {one}") } else { format!(" [{one}]") };
        }
        s
    }
}

const fn cmd(name: &'static str, call: Call, about: &'static str, args: &'static [Arg]) -> Command {
    Command { name, about, call, args, fixed: &[], confirm: None, stdin: None }
}

use Call::{Api, App};

pub(crate) const COMMANDS: &[Command] = &[
    cmd("session list", Api("GET", "sessions"), "Every session: status, note, order, account, folder and whether it is open now", &[]),
    cmd("session set", Api("PATCH", "session"), "Changes a session's status or note", &[
        SESSION,
        field("--status", Kind::One(&["todo", "doing", "done"]), "status", "to resume, in progress or done"),
        field("--note", Kind::Text, "note", "the note, replacing the one there (\"\" clears it)"),
    ]),
    cmd("session order", Api("POST", "order"), "Puts sessions in the order given, by priority", &[
        arg("id", Kind::Session, Into::List("ids"), "the sessions, first to last; the whole pending list").required(),
    ]),
    cmd("session places", Api("GET", "herdr-places"), "Where in herdr a session can be resumed: its window's spaces and tabs", &[SESSION]),
    cmd("session resume", Api("POST", "resume"), "Opens a closed session in a terminal, or brings an open one forward", &[
        SESSION,
        field("--opener", Kind::Text, "opener", "the shell and terminal app to open it with (default: the one in Settings)"),
        field("--herdr", Kind::Place, "herdr", "where in herdr, with a herdr opener"),
    ]),
    cmd("session close", Api("POST", "close"), "Ends an open session", &[SESSION])
        .confirm("ends the running Claude Code session: what it is doing stops (the transcript is kept)"),
    cmd("session transfer", Api("POST", "transfer"), "Copies a closed session to another account, or moves it", &[
        SESSION,
        field("--to", Kind::Text, "to", "the account's folder").required(),
        field("--remove", Kind::Switch, "remove", "move: delete it from the account it is in")
            .confirm(None, "deletes the session's files from the account it is in, once copied"),
    ]),
    cmd("suggestion accept", Api("PATCH", "session"), "Marks done a session that done detection suggested", &[SESSION])
        .fixed(&[("status", "done"), ("via", "suggestion")]),
    cmd("suggestion dismiss", Api("POST", "dismiss-suggestion"), "Dismisses a session's done suggestion", &[SESSION]),
    cmd("detection status", Api("GET", "classifier"), "When done detection last ran and runs next, and the login it uses", &[]),
    cmd("detection run", Api("POST", "classify"), "Runs done detection now (it sends closed sessions' last messages to Claude Haiku)", &[]),
    cmd("detection set", Api("PATCH", "classifier"), "Changes the Claude login done detection uses", &[
        field("--account", Kind::Text, "account", "an account's folder, or own: each session's own account")
            .required()
            .confirm(None, "done detection sends the sessions' prompts to Claude under that login, and spends its usage"),
    ]),
    cmd("insights show", Api("GET", "insights"), "Memory, pending work, prompts, costs and storage", &[]),
    cmd("tab close-idle", Api("POST", "close-idle-tabs"), "Closes the terminal's idle tabs", &[])
        .confirm("closes every terminal tab with nothing but a shell running, whoever opened it"),
    cmd("account list", Api("GET", "accounts"), "The Claude Code accounts (config folders) Hangar reads", &[]),
    cmd("account add", Api("POST", "accounts"), "Adds a Claude Code config folder", &[field("dir", Kind::Text, "dir", "the folder").required()])
        .confirm("Hangar reads that folder's sessions, resumes them under it and writes to its settings.json"),
    cmd("account set", Api("PATCH", "account"), "Changes an account", &[
        field("dir", Kind::Text, "dir", "the account's folder").required(),
        field("--name", Kind::Text, "name", "its name (\"\" goes back to the folder's)"),
        field("--color", Kind::Text, "color", "its color, as #rrggbb"),
        field("--hidden", Kind::OnOff, "hidden", "its sessions out of the list"),
        field("--cleanup-days", Kind::Days, "cleanupDays", "how long Claude Code keeps its transcripts")
            .confirm(None, "Claude Code deletes the account's transcripts older than that"),
    ]),
    cmd("account remove", Api("DELETE", "account"), "Takes an account off Hangar: one added by hand is forgotten, one found is hidden", &[
        field("dir", Kind::Text, "dir", "the account's folder").required(),
    ])
    .confirm("takes the account and its sessions off Hangar (its files stay)"),
    cmd("opener list", Api("GET", "openers"), "The shells and terminal apps sessions can open with, and the default", &[]),
    cmd("opener set", Api("PATCH", "openers"), "Changes the default shell and terminal app", &[
        field("--shell", Kind::Text, "shell", "the shell's id (\"\" goes back to the system's)"),
        field("--app", Kind::Text, "app", "the terminal app's id (\"\" goes back to the system's)"),
    ]),
    cmd("herdr status", Api("GET", "herdr"), "The herdr integration: its settings and whether hc answers", &[]),
    cmd("herdr set", Api("PATCH", "herdr"), "Changes the herdr integration", &[
        field("--enabled", Kind::OnOff, "enabled", "the integration, and with it the session hooks of every account that isn't hidden")
            .confirm(None, "on puts Hangar's session hooks in the settings.json of every account that isn't hidden, which Claude Code runs at each session's start and end; off takes them out, and sessions no longer come back in their herdr terminal after a restart"),
        field("--hc-path", Kind::Text, "hcPath", "the hc to call (\"\" goes back to finding it)")
            .confirm(None, "Hangar and the accounts' session hooks run the hc at this path"),
    ]),
    cmd("herdr window", Api("POST", "herdr-window"), "Opens herdr's window", &[]),
    cmd("machine info", Api("GET", "machine"), "The machine's name and system", &[]),
    cmd("machine list", Call::Machines, "The account's machines, the sign-in and the link to them", &[]),
    cmd("machine offer", Call::Offer, "Prints a code that adds a machine to the account, and waits for it to join", &[]),
    cmd("machine join", Call::Join, "Adds this machine to the account with the code another one shows", &[]).stdin("the code"),
    cmd("machine remove", Api("POST", "cloud/remove"), "Takes a machine off the account", &[
        field("machine", Kind::Text, "device", "its name or device key").required(),
    ])
    .confirm("takes the machine off the account: it has to be paired again to come back"),
    cmd("machine sign-in", Api("POST", "cloud/login"), "Starts the odahcam sign-in: prints the address to open in this machine's browser", &[]),
    cmd("machine sign-out", Api("POST", "cloud/logout"), "Signs this machine out of the odahcam account", &[])
        .confirm("signs this machine out: once its current connection ends, the others can't reach it until someone signs in again in its browser"),
    cmd("machine recover", Api("POST", "cloud/recover"), "Starts the account over when all its machines are lost: prints the address to open in this machine's browser", &[])
        .confirm("resets the account's machines: every other one has to be paired again"),
    cmd("remote status", Api("GET", "remote"), "Whether the account's other machines may control this one, and what they did", &[]),
    cmd("remote set", Api("PATCH", "remote"), "Lets the account's other machines control this one, or not", &[
        field("--enabled", Kind::OnOff, "enabled", "remote control").required()
            .confirm(Some("on"), "lets the account's other machines see, open and end this machine's sessions"),
    ]),
    cmd("app settings", Api("GET", "app"), "The app's own settings: Open at Login and the tray", &[]),
    cmd("app set", Api("PATCH", "app"), "Changes the app's own settings", &[
        field("--open-at-login", Kind::OnOff, "openAtLogin", "Open at Login"),
        field("--login-start", Kind::One(&["tray", "minimized", "window"]), "loginStart", "how it comes up at login"),
        field("--close-to-tray", Kind::OnOff, "closeToTray", "Windows: closing the window keeps Hangar in the tray"),
        field("--minimize-to-tray", Kind::OnOff, "minimizeToTray", "Windows: minimizing the window puts it in the tray"),
    ]),
    cmd("app status", App("status"), "Hangar's version, and its window: shown or not, minimized or not, its page and language", &[]),
    cmd("app show", App("show"), "Shows the window", &[]),
    cmd("app hide", App("hide"), "Hides the window; Hangar keeps running", &[]),
    cmd("app minimize", App("minimize"), "Minimizes the window", &[]),
    cmd("app reload", App("reload"), "Reloads the window's page", &[]),
    cmd("app view", App("view"), "Shows the window on one of its pages", &[
        arg("page", Kind::One(&["pending", "done", "insights", "settings"]), Into::Value, "the page").required(),
    ]),
    cmd("app language", App("language"), "Changes the window's language", &[
        arg("language", Kind::One(&["en", "pt"]), Into::Value, "the language").required(),
    ]),
    cmd("app quit", App("quit"), "Quits Hangar (the Claude Code sessions go on)", &[]),
];

/// Routes with no command, and why.
const EXCEPTIONS: &[(&str, &str, &str)] = &[
    ("POST", "cloud/callback", "the sign-in's answer, which the browser brings in a hangar:// link"),
    ("POST", "cloud/call", "what --machine goes through, only for what remote.rs allows"),
];

/// The app's menu and tray items, and the command that does the same.
const MENU: &[(&str, &str)] = &[
    ("login", "app set"),
    ("tray-login", "app set"),
    ("tray-open", "app show"),
    ("tray-quit", "app quit"),
    ("reload", "app reload"),
    ("settings", "app view"),
];

/// A menu item's id as it is, in debug builds only if it has a command.
pub fn menu(id: &'static str) -> &'static str {
    debug_assert!(
        MENU.iter().any(|(i, c)| *i == id && COMMANDS.iter().any(|k| k.name == *c)),
        "menu item {id} has no command (core/src/commands.rs)"
    );
    id
}

/// Debug builds: what an answered call used that no command can send, which refuses it (see the top of this file).
pub(crate) fn uncovered(method: &str, path: &str, body: &str, ok: bool) -> Option<String> {
    let mut parts = path.split('/').skip(2);
    let (first, second) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let action = if first == "cloud" && !second.is_empty() { format!("cloud/{second}") } else { first.to_string() };
    if EXCEPTIONS.iter().any(|(m, a, _)| (*m, *a) == (method, action.as_str())) {
        return None;
    }
    let cmds: Vec<&Command> = COMMANDS.iter().filter(|c| c.route() == Some((method, action.as_str()))).collect();
    if cmds.is_empty() {
        return ok.then(|| format!("{method} {action} has no command (core/src/commands.rs)"));
    }
    let Ok(Value::Object(sent)) = serde_json::from_str::<Value>(body) else { return None };
    let takes = |k: &str| {
        cmds.iter().any(|c| {
            (c.call == Call::Join && k == "code")
                || c.fixed.iter().any(|(f, _)| *f == k)
                || c.args.iter().any(|a| matches!(a.to, Into::Body(f) | Into::List(f) if f == k))
        })
    };
    let missing = sent.keys().find(|k| ok && !takes(k))?;
    Some(format!("{method} {action}: field {missing} has no command (core/src/commands.rs)"))
}

/// A command line, understood.
pub(crate) struct Invocation {
    pub command: &'static Command,
    /// The API path, with its id.
    pub path: String,
    pub body: Value,
    /// What an app action works on.
    pub value: Option<String>,
    pub machine: Option<String>,
    pub fields: Vec<String>,
}

pub(crate) enum Refused {
    /// Not a command line Hangar understands.
    Usage(String),
    /// It needs the person's go-ahead (--yes): what they would agree to.
    Confirm(Vec<&'static str>),
}

/// The command the words start with, and how many of them name it.
pub(crate) fn find(args: &[String]) -> Option<&'static Command> {
    let name = args.get(..2)?.join(" ");
    COMMANDS.iter().find(|c| c.name == name)
}

pub(crate) fn parse(args: &[String]) -> Result<Invocation, Refused> {
    let usage = |s: String| Refused::Usage(s);
    let command = find(args).ok_or_else(|| usage(format!("unknown command: {}", args.iter().take(2).cloned().collect::<Vec<_>>().join(" "))))?;
    let (mut machine, mut fields, mut yes) = (None, vec![], false);
    let mut given: Vec<(&Arg, Value, String)> = vec![];
    let mut positional = command.args.iter().filter(|a| !a.option());
    let mut rest = args[2..].iter();
    let mut list: Option<&Arg> = None;
    while let Some(word) = rest.next() {
        if !word.starts_with("--") {
            let a = match list {
                Some(a) => a,
                None => positional.next().ok_or_else(|| usage(format!("unexpected: {word}")))?,
            };
            if matches!(a.to, Into::List(_)) {
                list = Some(a);
            }
            given.push((a, a.value(word).map_err(usage)?, word.clone()));
            continue;
        }
        let (name, inline) = match word.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (word.as_str(), None),
        };
        let option = command.args.iter().find(|a| a.name == name);
        let switch = name == "--yes" || option.is_some_and(|a| a.kind == Kind::Switch);
        if option.is_none() && !["--yes", "--machine", "--fields"].contains(&name) {
            return Err(usage(format!("unknown option: {name}")));
        }
        let value = match (switch, inline) {
            (true, None) => String::new(),
            (true, Some(_)) => return Err(usage(format!("{name} takes no value"))),
            (false, Some(v)) => v,
            (false, None) => rest.next().cloned().ok_or_else(|| usage(format!("{name} needs a value")))?,
        };
        match (name, option) {
            (_, Some(a)) if given.iter().any(|(g, ..)| g.name == a.name) => return Err(usage(format!("{name} given twice"))),
            (_, Some(a)) => given.push((a, a.value(&value).map_err(usage)?, value)),
            ("--yes", _) => yes = true,
            ("--machine", _) if !command.remote() => return Err(usage(format!("{} runs on this machine only", command.name))),
            ("--machine", _) => machine = Some(value),
            _ => fields = value.split(',').map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect(),
        }
    }
    if let Some(a) = command.args.iter().find(|a| a.required && !given.iter().any(|(g, ..)| g.name == a.name)) {
        return Err(usage(format!("missing {}", a.name)));
    }
    // A change that changes nothing is a mistake in the command line.
    if matches!(command.call, Call::Api("PATCH", _)) && command.fixed.is_empty() && !given.iter().any(|(a, ..)| a.option()) {
        return Err(usage("nothing to change: give at least one option".into()));
    }
    let mut asks: Vec<&'static str> = command.confirm.into_iter().collect();
    asks.extend(given.iter().filter_map(|(a, _, v)| a.confirm.filter(|(when, _)| when.is_none_or(|w| w == v)).map(|(_, why)| why)));
    if !yes && !asks.is_empty() {
        return Err(Refused::Confirm(asks));
    }
    let mut path = match command.route() {
        Some((_, action)) => format!("/api/{action}"),
        None => String::new(),
    };
    let mut body = Map::new();
    body.extend(command.fixed.iter().map(|(k, v)| (k.to_string(), json!(v))));
    let mut value = None;
    for (a, v, raw) in given {
        match a.to {
            Into::Path => path = format!("{path}/{raw}"),
            Into::Body(k) => drop(body.insert(k.into(), v)),
            Into::List(k) => body.entry(k).or_insert_with(|| json!([])).as_array_mut().expect("a list").push(v),
            Into::Value => value = Some(raw),
        }
    }
    Ok(Invocation { command, path, body: if body.is_empty() { Value::Null } else { Value::Object(body) }, value, machine, fields })
}

/// `fields` of an answer: of each item of a list, or of the one object. One that isn't there is null.
pub(crate) fn pick(v: Value, fields: &[String]) -> Value {
    match v {
        _ if fields.is_empty() => v,
        Value::Array(items) => items.into_iter().map(|i| pick(i, fields)).collect(),
        Value::Object(mut o) => Value::Object(fields.iter().map(|f| (f.clone(), o.remove(f).unwrap_or(Value::Null))).collect()),
        v => v,
    }
}

const ABOUT: &str = "Hangar's controls from the command line. The running app does the work (it is started, without its window, when it
isn't running). Answers are JSON on stdout; errors go to stderr, with exit code 1, or 2 for a wrong command line.";

const OPTIONS: &str = "  --machine NAME   (commands marked m) on another machine of the account, by name or device key
  --fields a,b     only these fields of the answer
  --yes            (commands marked !) the person agreed to what the command says it does; without it, exit code 3";

/// `words`: none for every command, a group, or a command.
pub(crate) fn help(exe: &str, words: &[String]) -> Option<String> {
    if let Some(c) = find(words) {
        return Some(help_one(exe, c));
    }
    let group = words.first();
    let in_group = |c: &&Command| group.is_none_or(|g| c.name.split(' ').next() == Some(g));
    let cmds: Vec<&Command> = COMMANDS.iter().filter(in_group).collect();
    if cmds.is_empty() || words.len() > 1 {
        return None;
    }
    let width = cmds.iter().map(|c| c.name.len()).max().unwrap_or(0);
    let mut s = format!("{ABOUT}\n\nusage: {exe} <command> [arguments] [options]\n       {exe} help [command] [--json]\n\ncommands:\n");
    for c in cmds {
        let marks = format!("{}{}", if c.remote() { 'm' } else { ' ' }, if c.asks() { '!' } else { ' ' });
        s += &format!("  {:width$} {marks} {}\n", c.name, c.about);
    }
    Some(format!("{s}\noptions:\n{OPTIONS}\n"))
}

fn help_one(exe: &str, c: &Command) -> String {
    let mut s = format!("{}\n\nusage: {exe} {}\n", c.about, c.usage());
    for a in c.args {
        let shown = format!("{} {}", a.name, if a.option() { a.values() } else { String::new() });
        s += &format!("\n  {}\n      {}", shown.trim_end(), a.about);
        if let Some((when, why)) = a.confirm {
            s += &format!("\n      needs --yes{}: {why}", when.map(|w| format!(" with {w}")).unwrap_or_default());
        }
    }
    if !c.args.is_empty() {
        s.push('\n');
    }
    if let Some(what) = c.stdin {
        s += &format!("\nReads {what} from stdin, never from an argument.\n");
    }
    if let Some(why) = c.confirm {
        s += &format!("\nNeeds --yes, once the person agreed: {why}.\n");
    }
    if c.remote() {
        s += "\nTakes --machine NAME: another machine of the account.\n";
    }
    s
}

pub(crate) fn help_json() -> Value {
    COMMANDS
        .iter()
        .map(|c| {
            let args: Vec<Value> = c.args.iter().map(|a| json!({ "name": a.name, "values": a.values(), "required": a.required, "about": a.about,
                "confirm": a.confirm.map(|(when, why)| json!({ "value": when, "why": why })) })).collect();
            json!({ "command": c.name, "usage": c.usage(), "about": c.about, "args": args, "confirm": c.confirm, "stdin": c.stdin, "machine": c.remote() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;
    use std::collections::HashSet;

    const ID: &str = "0b0e7c1a-1111-4222-8333-944445555666";

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn ok(s: &str) -> Invocation {
        match parse(&words(s)) {
            Ok(i) => i,
            Err(Refused::Usage(e)) => panic!("{s}: {e}"),
            Err(Refused::Confirm(w)) => panic!("{s}: confirm {w:?}"),
        }
    }

    fn usage(s: &str) -> String {
        match parse(&words(s)) {
            Err(Refused::Usage(e)) => e,
            Err(Refused::Confirm(w)) => panic!("{s}: confirm {w:?}"),
            Ok(_) => panic!("{s}: accepted"),
        }
    }

    /// The routes the router's source matches on.
    fn routes() -> HashSet<(String, String)> {
        let src = include_str!("lib.rs");
        let arm = Regex::new(r#"\("(GET|POST|PATCH|PUT|DELETE)", "([a-z-]+)"\)"#).unwrap();
        let cloud = src.find("fn cloud_route").expect("cloud_route");
        let end = cloud + src[cloud..].find("\n    }\n").expect("the end of cloud_route");
        arm.captures_iter(src)
            .map(|c| {
                let inside = (cloud..end).contains(&c.get(0).unwrap().start());
                (c[1].to_string(), if inside { format!("cloud/{}", &c[2]) } else { c[2].to_string() })
            })
            .collect()
    }

    #[test]
    fn every_route_has_a_command_or_a_reason() {
        let routes = routes();
        assert!(routes.len() > 30, "the router is no longer read: {routes:?}");
        let covered: HashSet<(String, String)> = COMMANDS.iter().filter_map(Command::route).chain(EXCEPTIONS.iter().map(|(m, a, _)| (*m, *a)))
            .map(|(m, a)| (m.to_string(), a.to_string())).collect();
        let missing: Vec<_> = routes.difference(&covered).collect();
        assert!(missing.is_empty(), "no command for {missing:?}: add it to COMMANDS, or to EXCEPTIONS with the reason");
        let gone: Vec<_> = covered.difference(&routes).collect();
        assert!(gone.is_empty(), "commands for routes that are gone: {gone:?}");
    }

    #[test]
    fn exceptions_have_a_reason_and_no_command() {
        for (m, a, why) in EXCEPTIONS {
            assert!(!why.is_empty(), "{m} {a}");
            assert!(!COMMANDS.iter().any(|c| c.route() == Some((m, a))), "{m} {a} has a command");
        }
    }

    #[test]
    fn the_table_is_well_formed() {
        let mut names = HashSet::new();
        for c in COMMANDS {
            assert!(names.insert(c.name), "{} twice", c.name);
            assert_eq!(c.name.split(' ').count(), 2, "{}", c.name);
            assert!(!c.about.is_empty(), "{}", c.name);
            let mut args = HashSet::new();
            for a in c.args {
                assert!(args.insert(a.name) && !a.about.is_empty(), "{} {}", c.name, a.name);
                assert!(!["--yes", "--machine", "--fields", "--help"].contains(&a.name), "{} {}", c.name, a.name);
            }
        }
        for (id, c) in MENU {
            assert_eq!(menu(id), *id);
            assert!(names.contains(c), "{id}");
        }
    }

    #[test]
    fn another_machine_gets_what_remote_allows_and_nothing_else() {
        for (m, a) in remote::ALLOWED {
            assert!(COMMANDS.iter().any(|c| c.route() == Some((*m, *a)) && c.remote()), "{m} {a}");
        }
        for c in COMMANDS.iter().filter(|c| c.remote()) {
            assert!(remote::ALLOWED.contains(&c.route().unwrap()), "{}", c.name);
        }
        assert_eq!(ok("session list --machine studio").machine.as_deref(), Some("studio"));
        assert!(usage("account set /a --name x --machine studio").contains("this machine only"));
        assert!(usage("app quit --machine studio").contains("this machine only"));
        assert!(usage("machine list --machine studio").contains("this machine only"));
    }

    #[test]
    fn arguments_become_the_call() {
        let i = ok(&format!("session set {ID} --status done --note=x"));
        assert_eq!((i.path.as_str(), &i.body), (format!("/api/session/{ID}").as_str(), &json!({ "status": "done", "note": "x" })));
        let i = ok(&format!("suggestion accept {ID}"));
        assert_eq!(i.body, json!({ "status": "done", "via": "suggestion" }));
        let i = ok(&format!("session order {ID} {ID}"));
        assert_eq!((i.path.as_str(), &i.body), ("/api/order", &json!({ "ids": [ID, ID] })));
        assert_eq!(ok("session list").body, Value::Null);
        assert_eq!(ok("app view done").value.as_deref(), Some("done"));
        assert_eq!(ok("app set --open-at-login on --close-to-tray off").body, json!({ "openAtLogin": true, "closeToTray": false }));
        assert_eq!(ok("session list --fields id,title").fields, ["id", "title"]);
        for (place, v) in [("background", json!("background")), ("new-space", json!({ "space": null })), ("space:s1", json!({ "space": "s1" })), ("tab:a:b", json!({ "tab": "a:b" }))] {
            assert_eq!(ok(&format!("session resume {ID} --herdr {place}")).body, json!({ "herdr": v }));
        }
        assert_eq!(ok("account set /a --cleanup-days default --yes").body, json!({ "dir": "/a", "cleanupDays": null }));
        assert_eq!(ok("account set /a --cleanup-days 90 --yes").body, json!({ "dir": "/a", "cleanupDays": 90 }));
        // A value is taken as it is, dashes and all.
        let note: Vec<String> = ["session", "set", ID, "--note", "--yes is an option"].map(String::from).into();
        assert_eq!(parse(&note).ok().unwrap().body, json!({ "note": "--yes is an option" }));
    }

    #[test]
    fn wrong_command_lines_are_refused() {
        for (line, why) in [
            ("", "unknown command"),
            ("session", "unknown command"),
            ("session explode", "unknown command"),
            ("session set", "missing id"),
            ("session set nope --note x", "SESSION_ID"),
            ("app set", "nothing to change"),
            ("app set --open-at-login", "needs a value"),
            ("app set --open-at-login yes", "on|off"),
            ("app set --open-at-login on --open-at-login off", "twice"),
            ("app set --color red", "unknown option"),
            ("app view nowhere", "pending|done"),
            ("app view", "missing page"),
            ("app show now", "unexpected"),
            ("app quit --yes=1", "no value"),
            ("account set /a --cleanup-days 0", "DAYS"),
            ("account set /a", "nothing to change"),
            ("detection set", "missing --account"),
        ] {
            let e = usage(line);
            assert!(e.contains(why), "{line}: {e}");
        }
        assert!(usage(&format!("session set {ID}")).contains("nothing to change"));
        for place in ["space:", "tab:", "nowhere", "window:w1"] {
            assert!(usage(&format!("session resume {ID} --herdr {place}")).contains("new-space"), "{place}");
        }
    }

    #[test]
    fn what_cant_be_undone_waits_for_yes() {
        let asks = |s: &str| match parse(&words(s)) {
            Err(Refused::Confirm(w)) => !w.is_empty(),
            Ok(_) => false,
            Err(Refused::Usage(e)) => panic!("{s}: {e}"),
        };
        for s in [
            format!("session close {ID}"),
            format!("session transfer {ID} --to /b --remove"),
            "tab close-idle".into(),
            "account remove /a".into(),
            "account set /a --cleanup-days 1".into(),
            "herdr set --enabled off".into(),
            // On puts the session hooks in every account's settings.json.
            "herdr set --enabled on".into(),
            "herdr set --hc-path /opt/hc".into(),
            "account add /a".into(),
            "detection set --account own".into(),
            "machine remove studio".into(),
            "machine sign-out".into(),
            "machine recover".into(),
            "remote set --enabled on".into(),
        ] {
            assert!(asks(&s), "{s}");
            assert!(!asks(&format!("{s} --yes")), "{s} --yes");
        }
        for s in [format!("session transfer {ID} --to /b"), "remote set --enabled off".into(), "account set /a --name x".into()] {
            assert!(!asks(&s), "{s}");
        }
    }

    #[test]
    fn a_route_or_field_without_a_command_is_refused() {
        assert_eq!(uncovered("PATCH", "/api/app", r#"{"openAtLogin":true}"#, true), None);
        assert!(uncovered("PATCH", "/api/app", r#"{"newSetting":true}"#, true).unwrap().contains("newSetting"));
        for path in [format!("/api/session/{ID}"), "/api/cloud/join".into()] {
            let method = if path.ends_with("join") { "POST" } else { "PATCH" };
            assert!(uncovered(method, &path, r#"{"newField":1}"#, true).unwrap().contains("newField"), "{path}");
        }
        assert!(uncovered("POST", "/api/new-thing", "", true).unwrap().contains("new-thing"));
        assert!(uncovered("POST", "/api/cloud/new-thing", "", true).unwrap().contains("cloud/new-thing"));
        // Refused anyway: the route's own error is what's shown.
        assert_eq!(uncovered("POST", "/api/new-thing", "", false), None);
        assert_eq!(uncovered("PATCH", "/api/app", r#"{"newSetting":true}"#, false), None);
        assert_eq!(uncovered("POST", "/api/cloud/call", r#"{"device":"x"}"#, true), None);
        assert_eq!(uncovered("POST", "/api/cloud/join", r#"{"code":"x"}"#, true), None);
        assert_eq!(uncovered("PATCH", &format!("/api/session/{ID}"), r#"{"status":"done","via":"suggestion"}"#, true), None);
    }

    #[test]
    fn help_covers_the_table() {
        let all = help("hangar-cli", &[]).unwrap();
        for c in COMMANDS {
            assert!(all.contains(c.name) && all.contains(c.about), "{}", c.name);
            let one = help("hangar-cli", &words(c.name)).unwrap();
            assert!(one.contains(c.about) && c.args.iter().all(|a| one.contains(a.name) && one.contains(a.about)), "{}", c.name);
            assert_eq!(one.contains("--yes"), c.asks(), "{}", c.name);
            assert_eq!(one.contains("--machine"), c.remote(), "{}", c.name);
        }
        // A command's help, whole: what it does, how it is written, each argument, what it needs.
        assert_eq!(
            help("hangar-cli", &words("session transfer")).unwrap(),
            "Copies a closed session to another account, or moves it\n\nusage: hangar-cli session transfer <id> --to TEXT [--remove]\n\n  id\n      the session\n  --to TEXT\n      the account's folder\n  --remove\n      move: delete it from the account it is in\n      needs --yes: deletes the session's files from the account it is in, once copied\n"
        );
        assert_eq!(help("hangar-cli", &words("app show")).unwrap(), "Shows the window\n\nusage: hangar-cli app show\n");
        assert!(help("hangar-cli", &words("session order")).unwrap().contains("usage: hangar-cli session order <id>...\n"));
        let group = help("hangar-cli", &words("herdr")).unwrap();
        assert!(group.contains("herdr window") && !group.contains("herdr restore") && !group.contains("session list"));
        assert!(help("hangar-cli", &words("nothing")).is_none() && help("hangar-cli", &words("herdr nothing")).is_none());
        assert_eq!(help_json().as_array().unwrap().len(), COMMANDS.len());
    }

    #[test]
    fn fields_of_an_answer() {
        let f = |s: &str| s.split(',').map(String::from).collect::<Vec<_>>();
        assert_eq!(pick(json!([{ "a": 1, "b": 2 }]), &f("b,c")), json!([{ "b": 2, "c": null }]));
        assert_eq!(pick(json!({ "a": 1, "b": 2 }), &f("a")), json!({ "a": 1 }));
        assert_eq!(pick(json!({ "a": 1 }), &[]), json!({ "a": 1 }));
    }
}
