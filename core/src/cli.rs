// Hangar from a command line: `hangar-cli <command>` (commands.rs has them all), a console program beside the app's.
// The app's own executable takes two of them as flags, with plain text answers: `Hangar --offer` and `Hangar --pair`
// (the code on stdin).
//
// The running app does the work. The command writes its request in a reply file and starts the app again with the
// file's path; the single instance plugin hands those arguments to the running app (or that launch becomes the app,
// without its window), which reads the request from the file and answers below it, one JSON line at a time:
// {"ack": true} once it has it, {"out": value} and {"err": text} to print, {"exit": code} to end. What was asked never
// travels in those arguments, which other local users can see (ps, and on macOS the plugin's socket in /tmp); the
// pairing code isn't taken from the command's own either, only from stdin. Only a local process can pass arguments,
// unlike a hangar:// link, which any web page can open.
use crate::cloud::service::Cloud;
use crate::commands::{self, Call, Invocation, Refused};
use crate::{Hangar, Reply};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const REPLY: &str = "--reply";
const PREFIX: &str = "hangar-reply-";
/// A request's size, as much as the API takes over HTTP (a note can be long).
const REQUEST_MAX: u64 = 1_000_000;
/// How long the app may take to have the request: it may have to start, and read every transcript first.
const ACK_WAIT: Duration = Duration::from_secs(90);
/// How long a member waits for the joining machine once its code is up: the code's life (300 s), and ADD_WAIT.
const OFFER_WAIT: Duration = Duration::from_secs(315);
/// How long the link may take to be online with the chain seen.
const READY_WAIT: Duration = Duration::from_secs(30);
const PAIR_WAIT: Duration = Duration::from_secs(60);
/// How long an accepted code's device may take to be in the chain.
const ADD_WAIT: Duration = Duration::from_secs(15);
/// How long the app may take to answer, once it has the request: longer than any command's own wait.
const ANSWER_WAIT: Duration = Duration::from_secs(650);

const FAILED: i32 = 1;
const USAGE: i32 = 2;
const CONFIRM: i32 = 3;

/// The desktop app as the commands need it: its core, and what is outside the core's API.
pub trait App: Send + Sync + 'static {
    fn hangar(&self) -> Arc<Hangar>;
    /// The API as the app's own page calls it (the login item follows its setting).
    fn api(&self, method: &str, path: &str, body: &str) -> Reply;
    /// A `Call::App` command (commands.rs), with its value if it takes one; what it answers.
    fn act(&self, action: &str, value: Option<&str>) -> Result<Value, String>;
    /// A command changed something: the window's page catches up.
    fn changed(&self);
}

/// The app's own flags, from before hangar-cli, and the commands they are.
const FLAGS: &[(&str, [&str; 2])] = &[("--offer", ["machine", "offer"]), ("--pair", ["machine", "join"])];

fn flag(argv: &[String]) -> Option<Vec<String>> {
    FLAGS.iter().find(|(f, _)| argv.get(1).is_some_and(|a| a == f)).map(|(_, c)| c.map(String::from).into())
}

/// Whether the app was started by a command, to answer it: it comes up without its window.
pub fn launched(argv: &[String]) -> bool {
    reply_arg(argv).is_some()
}

/// The reply file's path, in the one form a command starts the app with: `<exe> --reply <path>`. Nowhere else in the
/// arguments: a launch with other arguments (a hangar:// link on Windows comes as one) can't slip it in.
fn reply_arg(argv: &[String]) -> Option<&str> {
    (argv.len() == 3 && argv[1] == REPLY).then(|| argv[2].as_str())
}

/// In the app's executable, before the app starts: Some(exit code) when it was one of its flags.
pub fn client() -> Option<i32> {
    let argv: Vec<String> = std::env::args().collect();
    if launched(&argv) {
        return None;
    }
    let args = flag(&argv)?;
    attach_console();
    if argv.len() > 2 {
        eprintln!("usage: Hangar --offer | Hangar --pair (the code on stdin)");
        return Some(USAGE);
    }
    Some(ask(&args, std::env::current_exe().map_err(|e| e.to_string()), true))
}

/// hangar-cli, whole.
pub fn run() -> i32 {
    let argv: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    let args = &argv[1..];
    const EXE: &str = "hangar-cli";
    if args.iter().any(|a| a == "--version") && args.len() == 1 {
        println!("{EXE} {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let asks_help = |a: &String| a == "--help" || a == "-h";
    let last_help = args.last().is_some_and(asks_help);
    if args.is_empty() || args[0] == "help" || last_help {
        let words: Vec<String> = args.iter().skip(usize::from(args.first().is_some_and(|a| a == "help"))).filter(|a| !asks_help(a)).cloned().collect();
        if words == ["--json"] {
            return print(&commands::help_json());
        }
        // `<command> <its arguments> --help` is about the command.
        let about = if last_help && commands::find(&words).is_some() { &words[..2] } else { &words[..] };
        return match commands::help(EXE, about) {
            Some(text) => write_out(text.trim_end()),
            None => {
                eprintln!("hangar: no such command: {}\nsee: {EXE} help", words.join(" "));
                USAGE
            }
        };
    }
    match commands::parse(args) {
        Ok(_) => ask(args, app_exe(), false),
        Err(Refused::Usage(e)) => {
            let about = commands::find(args).map(|c| format!(" {}", c.name)).unwrap_or_default();
            eprintln!("hangar: {e}\nsee: {EXE} help{about}");
            USAGE
        }
        Err(Refused::Confirm(why)) => {
            eprintln!("hangar: not done, the person has to agree first. This {}.\nOnce they did, run it again with --yes", why.join("; it "));
            CONFIRM
        }
    }
}

/// The app's executable, beside this one (Hangar.app/Contents/MacOS, the install folder on Windows, target/debug).
fn app_exe() -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    // A link to hangar-cli (one on the PATH) leads to the app too. Windows gives the long form of the path, which the
    // app would then take for its own (and write in the login item): back to the usual one.
    let me = me.canonicalize().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let me = me.to_str().and_then(|p| p.strip_prefix(r"\\?\")).filter(|p| !p.starts_with(r"UNC\")).map(PathBuf::from).unwrap_or(me);
    let dir = me.parent().ok_or("no folder")?;
    ["Hangar", "hangar"]
        .iter()
        .map(|n| dir.join(format!("{n}{}", std::env::consts::EXE_SUFFIX)))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("Hangar isn't in {}", dir.display()))
}

/// A reader gone early (`| head`) isn't an error of ours.
fn write_out(text: &str) -> i32 {
    let _ = writeln!(std::io::stdout(), "{text}");
    0
}

fn print(v: &Value) -> i32 {
    write_out(&serde_json::to_string_pretty(v).unwrap_or_default())
}

/// One answer as the app's flags have always printed it.
fn plain(v: &Value) -> Vec<String> {
    let mut out: Vec<String> = v["code"].as_str().map(String::from).into_iter().collect();
    out.extend(v["joined"].as_str().map(|d| format!("joined: {d}")));
    out.extend(v["paired"].as_str().map(|d| format!("paired: {d}")));
    out
}

/// Hands `args` to the app and prints its answers; the exit code.
fn ask(args: &[String], exe: Result<PathBuf, String>, as_flag: bool) -> i32 {
    let mut secret = None;
    if let Some(what) = commands::find(args).and_then(|c| c.stdin) {
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() || line.trim().is_empty() {
            eprintln!("hangar: {} goes on stdin, and it is empty", what);
            return USAGE;
        }
        secret = Some(line.trim().to_string());
    }
    let request = json!({ "args": args, "stdin": secret }).to_string();
    exe.and_then(|exe| exchange(exe, &request, as_flag)).unwrap_or_else(|e| {
        eprintln!("hangar: {e}");
        FAILED
    })
}

fn exchange(exe: PathBuf, request: &str, as_flag: bool) -> Result<i32, String> {
    if request.len() as u64 >= REQUEST_MAX {
        return Err("too long".into());
    }
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| "no random source")?;
    let name: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let path = std::env::temp_dir().join(format!("{PREFIX}{name}.jsonl"));
    let mut new = OpenOptions::new();
    new.write(true).create_new(true);
    // The person's own, wherever the temp folder is: it holds the pairing code and their sessions.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    let first = format!("{request}\n");
    let created = new.open(&path).and_then(|mut f| f.write_all(first.as_bytes())).and_then(|_| File::open(&path));
    // One command at a time until the app has its request: on macOS two launches at once, with Hangar closed, could
    // both become the app (the plugin looks for a running one and only then takes its place).
    let turn = File::create(std::env::temp_dir().join("hangar-cli.lock")).ok().filter(|f| f.lock().is_ok());
    let code = match created {
        Ok(file) => launch(exe, &path).and_then(|_| follow(file, first.len() as u64, as_flag, turn)),
        Err(e) => Err(format!("can't create {}: {e}", path.display())),
    };
    let _ = std::fs::remove_file(&path);
    code
}

fn launch(exe: PathBuf, reply: &std::path::Path) -> Result<(), String> {
    let mut c = Command::new(exe);
    c.arg(REPLY).arg(reply).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // It may become the app: out of this command's process group, which a Ctrl+C or a closing terminal takes down.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    #[cfg(windows)]
    {
        // A child gets every inheritable handle, this command's own output among them: the app would hold it open for
        // as long as it runs, and whoever reads it to the end (a shell, an agent) would wait until Hangar quits.
        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(n: u32) -> isize;
            fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> i32;
        }
        const HANDLE_FLAG_INHERIT: u32 = 1;
        // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE.
        for n in [-10i32, -11, -12] {
            unsafe { SetHandleInformation(GetStdHandle(n as u32), HANDLE_FLAG_INHERIT, 0) };
        }
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x200;
        std::os::windows::process::CommandExt::creation_flags(&mut c, CREATE_NEW_PROCESS_GROUP);
    }
    c.spawn().map(drop).map_err(|e| e.to_string())
}

/// Prints what the app answers in `file`, from `at` on, until it says the exit code. `turn` is let go of once the app
/// has the request.
fn follow(mut file: File, mut at: u64, as_flag: bool, mut turn: Option<File>) -> Result<i32, String> {
    let (mut since, mut limit) = (Instant::now(), ACK_WAIT);
    // Bytes, not text: a read can stop in the middle of a character.
    let mut pending: Vec<u8> = vec![];
    while since.elapsed() < limit {
        std::thread::sleep(Duration::from_millis(40));
        let mut chunk = vec![];
        file.seek(SeekFrom::Start(at)).and_then(|_| file.read_to_end(&mut chunk)).map_err(|e| e.to_string())?;
        at += chunk.len() as u64;
        pending.extend(chunk);
        while let Some(n) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=n).collect();
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if v["ack"] == true {
                drop(turn.take());
                (since, limit) = (Instant::now(), ANSWER_WAIT);
            }
            if let Some(out) = v.get("out") {
                if as_flag {
                    for l in plain(out) {
                        write_out(&l);
                    }
                } else {
                    print(out);
                }
            }
            if let Some(e) = v["err"].as_str() {
                eprintln!("hangar: {e}");
            }
            if let Some(c) = v["exit"].as_i64() {
                return Ok(c as i32);
            }
        }
    }
    Err("no answer from Hangar".into())
}

/// A Windows GUI program has no console of its own: print in the one it was started from, unless its output is
/// already going somewhere.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(n: u32) -> isize;
            fn AttachConsole(pid: u32) -> i32;
        }
        const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        if GetStdHandle(STD_OUTPUT_HANDLE) == 0 {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// The reply file of a request: only one the command made, in the temp folder under its own name, so the arguments
/// can't make the app write anywhere else.
fn reply_file(argv: &[String]) -> Option<File> {
    let p = PathBuf::from(reply_arg(argv)?);
    let name = p.file_name()?.to_str()?;
    let hex = name.strip_prefix(PREFIX)?.strip_suffix(".jsonl")?;
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let tmp = std::env::temp_dir().canonicalize().ok()?;
    if p.parent()?.canonicalize().ok()? != tmp || !std::fs::symlink_metadata(&p).ok()?.is_file() {
        return None;
    }
    let mut open = OpenOptions::new();
    open.read(true).append(true);
    // Not through a link put there after the look above, and checked on what was opened: a regular file of this
    // user's that only they can read and write, as the command made it.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut open, libc::O_NOFOLLOW);
    let f = open.open(&p).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata().ok()?;
        // SAFETY: getuid has no failure mode.
        if !m.is_file() || m.uid() != unsafe { libc::getuid() } || m.mode() & 0o077 != 0 {
            return None;
        }
    }
    Some(f)
}

/// The reply file, and its first line: the command's words and what it read from stdin.
fn read_request(argv: &[String]) -> Option<(File, Vec<String>, Option<String>)> {
    let mut f = reply_file(argv)?;
    let mut text = String::new();
    (&mut f).take(REQUEST_MAX).read_to_string(&mut text).ok()?;
    let v: Value = serde_json::from_str(text.lines().next()?).ok()?;
    let args = v["args"].as_array()?.iter().map(|a| a.as_str().map(String::from)).collect::<Option<_>>()?;
    Some((f, args, v["stdin"].as_str().map(String::from)))
}

/// In the running app, for the arguments a launch handed over: true when they were a command's, answered on a thread
/// of its own.
pub fn serve(app: impl App, argv: &[String]) -> bool {
    if !launched(argv) {
        return false;
    }
    let Some((mut out, args, secret)) = read_request(argv) else { return true };
    std::thread::spawn(move || {
        let mut say = |v: Value| {
            let _ = writeln!(out, "{v}");
        };
        say(json!({ "ack": true }));
        let code = match commands::parse(&args) {
            Ok(call) => match answer(&app, &call, secret.as_deref(), &mut |v| say(json!({ "out": commands::pick(v, &call.fields) }))) {
                Ok(code) => code,
                Err(e) => {
                    say(json!({ "err": e }));
                    FAILED
                }
            },
            // The command checked it already: an app of another version, still running.
            Err(_) => {
                say(json!({ "err": "the running Hangar doesn't know this command: quit it and open it again" }));
                USAGE
            }
        };
        say(json!({ "exit": code }));
    });
    true
}

fn reply(r: Reply) -> Result<Value, String> {
    if r.status < 400 { Ok(r.body) } else { Err(r.body["error"].as_str().map_or_else(|| r.status.to_string(), String::from)) }
}

/// Runs a command, its answers going to `out`; the exit code.
fn answer(app: &impl App, call: &Invocation, secret: Option<&str>, out: &mut dyn FnMut(Value)) -> Result<i32, String> {
    let cloud = || app.hangar().cloud().ok_or_else(|| "cloud_off".to_string());
    match call.command.call {
        Call::App(action) => out(app.act(action, call.value.as_deref())?),
        Call::Machines => out(match app.hangar().cloud() {
            Some(c) => machines(&c),
            None => reply(app.api("GET", &call.path, ""))?,
        }),
        Call::Offer => offer(cloud()?.as_ref(), out)?,
        Call::Join => join(cloud()?.as_ref(), secret.ok_or("no code")?, out)?,
        Call::Api(method, action) => {
            let mut body = call.body.clone();
            if action == "cloud/remove" {
                let c = cloud()?;
                ready(&c)?;
                body["device"] = json!(device(&c, body["device"].as_str().unwrap_or(""))?);
            }
            let text = if body.is_null() { String::new() } else { body.to_string() };
            let r = match &call.machine {
                Some(name) => {
                    let c = cloud()?;
                    ready(&c)?;
                    c.call(&device(&c, name)?, method, &call.path, &text)
                }
                None => app.api(method, &call.path, &text),
            };
            let v = reply(r)?;
            if method != "GET" {
                app.changed();
            }
            // Some of it didn't work (an answer with a `failed` list): said by the exit code too.
            let failed = v["failed"].as_array().is_some_and(|f| !f.is_empty());
            out(v);
            return Ok(if failed { FAILED } else { 0 });
        }
    }
    Ok(0)
}

/// The account's machines as GET /api/cloud has them, each with the name it gives itself (null when it can't be
/// asked). The code on show is left out: only the command that made it prints it.
fn machines(cloud: &Cloud) -> Value {
    let mut s = cloud.status();
    if let Some(o) = s.as_object_mut() {
        o.remove("offer");
    }
    if let Some(list) = s["machines"].as_array_mut() {
        std::thread::scope(|t| {
            for m in list.iter_mut() {
                t.spawn(move || {
                    m["name"] = if m["me"] == true {
                        json!(sysinfo::System::host_name())
                    } else if m["online"] == true {
                        let r = cloud.call(m["device"].as_str().unwrap_or(""), "GET", "/api/machine", "");
                        if r.status < 400 { r.body["name"].clone() } else { Value::Null }
                    } else {
                        Value::Null
                    };
                });
            }
        });
    }
    s
}

/// The device key of the machine `asked` names: its key, the start of one, or the name it gives itself (this one only
/// by its key).
fn device(cloud: &Cloud, asked: &str) -> Result<String, String> {
    let keys = |list: &Value| -> Vec<String> { list.as_array().into_iter().flatten().filter_map(|m| m["device"].as_str().map(String::from)).collect() };
    let known = keys(&cloud.status()["machines"]);
    if known.iter().any(|d| d == asked) {
        return Ok(asked.into());
    }
    let named: Vec<String> = machines(cloud)["machines"].as_array().into_iter().flatten()
        .filter(|m| m["me"] != true && m["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(asked))).filter_map(|m| m["device"].as_str().map(String::from)).collect();
    // Six characters, as Settings show: fewer could be a name mistyped.
    let found = if named.is_empty() && asked.len() >= 6 { known.into_iter().filter(|d| d.starts_with(asked)).collect() } else { named };
    match found.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err("unknown_machine".into()),
        _ => Err("more than one machine has that name: use its device key".into()),
    }
}

/// Waits for the link to be online with the chain seen.
fn ready(cloud: &Cloud) -> Result<(), String> {
    wait(READY_WAIT, || link(&cloud.status())).unwrap_or(Err("not_online".into()))
}

/// What GET /api/cloud says of the link: ready, never going to be, or None, still on its way.
fn link(s: &Value) -> Option<Result<(), String>> {
    match s["link"]["state"].as_str() {
        Some("signed_out") => Some(Err("signed_out".to_string())),
        Some("online") if s["trust"]["state"] != "unknown" => Some(Ok(())),
        _ => None,
    }
}

fn offer(cloud: &Cloud, out: &mut dyn FnMut(Value)) -> Result<(), String> {
    ready(cloud)?;
    out(json!({ "code": cloud.offer()? }));
    let mut gone: Option<Instant> = None;
    let joined = wait(OFFER_WAIT, || offered(&cloud.status(), &mut gone, Instant::now()));
    out(json!({ "joined": joined.unwrap_or(Err("code_expired".into()))? }));
    Ok(())
}

/// What became of the code on show, from GET /api/cloud at `now`: who joined with it, expired, or None, still waiting.
/// An accepted code stops being shown before its device is in the chain: only a code `gone` for a while without anyone
/// joined has expired.
fn offered(s: &Value, gone: &mut Option<Instant>, now: Instant) -> Option<Result<String, String>> {
    if let Some(d) = s["joined"].as_str() {
        return Some(Ok(d.to_string()));
    }
    if !s["offer"].is_null() {
        *gone = None;
        return None;
    }
    let since = *gone.get_or_insert(now);
    (now - since >= ADD_WAIT).then(|| Err("code_expired".to_string()))
}

fn join(cloud: &Cloud, code: &str, out: &mut dyn FnMut(Value)) -> Result<(), String> {
    ready(cloud)?;
    cloud.join(code)?;
    wait(PAIR_WAIT, || {
        let s = cloud.status();
        if s["trust"]["state"] == "member" {
            return Some(Ok(()));
        }
        if s["joinRefused"] == true {
            return Some(Err("refused".to_string()));
        }
        (s["joining"] == false).then(|| Err("no_answer".to_string()))
    })
    .unwrap_or(Err("no_answer".into()))?;
    out(json!({ "paired": cloud.status()["device"] }));
    Ok(())
}

fn wait<T>(limit: Duration, mut check: impl FnMut() -> Option<T>) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(v) = check() {
            return Some(v);
        }
        if start.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reply_file_is_only_one_the_command_made() {
        let name = format!("{PREFIX}{}.jsonl", "ab".repeat(16));
        let ok = std::env::temp_dir().join(&name);
        std::fs::write(&ok, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Another user could read or write one open to them: refused, as only the command's own 0600 is taken.
            std::fs::set_permissions(&ok, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(reply_file(&args(&["h", REPLY, ok.to_str().unwrap()])).is_none(), "open to others");
            std::fs::set_permissions(&ok, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(reply_file(&args(&["h", REPLY, ok.to_str().unwrap()])).is_some());
        // Only in the form the command starts the app with.
        assert!(reply_file(&args(&["h", "hangar://x", REPLY, ok.to_str().unwrap()])).is_none());
        assert!(reply_file(&args(&["h", REPLY, ok.to_str().unwrap(), "more"])).is_none());
        let missing = std::env::temp_dir().join(format!("{PREFIX}{}.jsonl", "cd".repeat(16)));
        assert!(reply_file(&args(&["h", REPLY, missing.to_str().unwrap()])).is_none());
        let elsewhere = std::env::temp_dir().join("x").join(&name);
        assert!(reply_file(&args(&["h", REPLY, elsewhere.to_str().unwrap()])).is_none());
        std::fs::remove_file(&ok).unwrap();
        // Each of these is there, with one thing wrong: the name, the folder, not being a file.
        let dir = std::env::temp_dir().join(format!("hangar-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let there = |p: PathBuf| {
            std::fs::write(&p, "").unwrap();
            p
        };
        let tmp = std::env::temp_dir();
        for p in [
            there(tmp.join(format!("hangar-cli-test-{}.txt", std::process::id()))),
            there(tmp.join(format!("{PREFIX}{}.jsonl", "zz".repeat(16)))),
            there(tmp.join(format!("{PREFIX}abcd{}.jsonl", std::process::id()))),
            there(dir.join(&name)),
        ] {
            assert!(reply_file(&args(&["h", REPLY, p.to_str().unwrap()])).is_none(), "{}", p.display());
            std::fs::remove_file(&p).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
        let folder = tmp.join(format!("{PREFIX}{}.jsonl", "ac".repeat(16)));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(reply_file(&args(&["h", REPLY, folder.to_str().unwrap()])).is_none());
        std::fs::remove_dir(&folder).unwrap();
        #[cfg(unix)]
        {
            let (target, link) = (there(tmp.join(format!("hangar-cli-test-{}.target", std::process::id()))), tmp.join(format!("{PREFIX}{}.jsonl", "ad".repeat(16))));
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(reply_file(&args(&["h", REPLY, link.to_str().unwrap()])).is_none(), "a link leads elsewhere");
            std::fs::remove_file(&link).unwrap();
            std::fs::remove_file(&target).unwrap();
        }
    }

    #[test]
    fn the_command_outwaits_the_app() {
        assert!(ANSWER_WAIT > READY_WAIT + OFFER_WAIT);
        assert!(ANSWER_WAIT > READY_WAIT + PAIR_WAIT);
        assert!(OFFER_WAIT >= Duration::from_secs(300) + ADD_WAIT);
    }

    #[test]
    fn a_code_expires_once_gone_for_a_while_with_nobody_joined() {
        let (shown, none) = (json!({ "offer": "123456", "joined": null }), json!({ "offer": null, "joined": null }));
        let (t0, mut gone) = (Instant::now(), None);
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(offered(&shown, &mut gone, at(0)), None);
        assert_eq!(offered(&shown, &mut gone, at(200)), None);
        // Gone, maybe accepted; shown again, it starts over.
        assert_eq!(offered(&none, &mut gone, at(201)), None);
        assert_eq!(offered(&shown, &mut gone, at(210)), None);
        assert_eq!(offered(&none, &mut gone, at(220)), None);
        assert_eq!(offered(&none, &mut gone, at(234)), None);
        assert_eq!(offered(&none, &mut gone, at(235)), Some(Err("code_expired".into())));
        assert_eq!(offered(&json!({ "offer": null, "joined": "K" }), &mut gone, at(236)), Some(Ok("K".into())));
    }

    #[test]
    fn the_link_is_ready_once_online_with_the_chain_seen() {
        let s = |link: &str, trust: &str| super::link(&json!({ "link": { "state": link }, "trust": { "state": trust } }));
        assert_eq!(s("online", "member"), Some(Ok(())));
        assert_eq!(s("online", "not_paired"), Some(Ok(())));
        assert_eq!(s("online", "unknown"), None);
        assert_eq!(s("connecting", "member"), None);
        assert_eq!(s("signed_out", "unknown"), Some(Err("signed_out".into())));
    }

    // The code comes from the reply file, never from the arguments.
    #[test]
    fn requests() {
        assert_eq!(flag(&args(&["h", "--pair"])), Some(args(&["machine", "join"])));
        assert_eq!(flag(&args(&["h", "hangar://auth/callback?x --pair"])), None);
        assert!(!launched(&args(&["h", "--hidden"])) && launched(&args(&["h", REPLY, "f"])));
        // Anywhere but right after the executable, or with more after it, it isn't a command's launch.
        assert!(!launched(&args(&["h", "hangar://x", REPLY, "f"])) && !launched(&args(&["h", REPLY, "f", "g"])) && !launched(&args(&["h", REPLY])));

        let path = std::env::temp_dir().join(format!("{PREFIX}{}.jsonl", "ef".repeat(16)));
        let request = |text: &str| {
            std::fs::write(&path, format!("{text}\n")).unwrap();
            // As the command makes it: its owner's alone.
            #[cfg(unix)]
            std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
            read_request(&args(&["h", REPLY, path.to_str().unwrap()])).map(|(_, a, s)| (a, s))
        };
        assert_eq!(request(r#"{"args":["machine","join"],"stdin":"ABC123"}"#), Some((args(&["machine", "join"]), Some("ABC123".into()))));
        assert_eq!(request(r#"{"args":["session","list"],"stdin":null}"#), Some((args(&["session", "list"]), None)));
        assert_eq!(request(r#"{"args":["session",1]}"#), None);
        assert_eq!(request("nonsense"), None);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn every_flag_is_a_command() {
        for (f, c) in FLAGS {
            assert!(commands::parse(&args(c)).is_ok(), "{f}");
        }
    }

    #[test]
    fn the_flags_answers_are_plain_text() {
        assert_eq!(plain(&json!({ "code": "123456" })), ["123456"]);
        assert_eq!(plain(&json!({ "joined": "K" })), ["joined: K"]);
        assert_eq!(plain(&json!({ "paired": "K" })), ["paired: K"]);
    }
}
