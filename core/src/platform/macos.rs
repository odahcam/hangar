// macOS: Terminal.app through AppleScript, memory from `footprint`.
use super::{Caps, Platform, Tab};
use crate::proc::run;
use std::collections::{BTreeMap, HashMap};
use std::ffi::{CString, OsStr, OsString};
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::LazyLock;
use std::time::Duration;

pub struct MacOs;

// Overridable so tests can stand in for Terminal.
static OSASCRIPT: LazyLock<String> = LazyLock::new(|| std::env::var("HANGAR_OSASCRIPT").unwrap_or_else(|_| "osascript".into()));
const T: Duration = Duration::from_secs(8);

// Inside a Terminal tell block `tab` means Terminal's tab class, so the separator is spelled out.
const TABS_SCRIPT: &str = r#"set out to ""
set sep to ASCII character 9
tell application "Terminal" to repeat with w in windows
repeat with t in tabs of w
set out to out & (tty of t) & sep & (busy of t) & sep & (custom title of t) & linefeed
end repeat
end repeat
return out"#;

fn as_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

// The account's login shell. Overridable so tests can stand in for it.
static LOGIN_SHELL: LazyLock<String> = LazyLock::new(|| {
    std::env::var("HANGAR_LOGIN_SHELL").unwrap_or_else(|_| {
        // SAFETY: getpwuid returns a pointer into static storage or null; it is read once, here, before any other call.
        unsafe {
            let pw = libc::getpwuid(libc::getuid());
            if pw.is_null() || (*pw).pw_shell.is_null() {
                return String::new();
            }
            std::ffi::CStr::from_ptr((*pw).pw_shell).to_string_lossy().into_owned()
        }
    })
});

pub(crate) fn login_shell() -> String {
    LOGIN_SHELL.clone()
}

// Overridable so tests can stand in for the apps it opens.
static OPEN: LazyLock<String> = LazyLock::new(|| std::env::var("HANGAR_OPEN").unwrap_or_else(|_| "open".into()));

pub(crate) fn open_bin() -> String {
    OPEN.clone()
}

/// What a terminal app runs, as a script of its own: `body` (POSIX sh) after a cd into `cwd`. Terminal types into the
/// shell its window opens with, and iTerm2 into its profile's, which may not be the login shell nor POSIX (fish reads
/// \' inside single quotes as an escape, PowerShell and nu quote otherwise): a quoted line typed there could end its
/// quote early and run the rest. So nothing quoted is typed: the script, run by /bin/sh, holds the quoting, and only
/// its path is typed, made of characters every shell takes as they are. It removes itself as it starts. Its folder is
/// Hangar's own, private to the person.
pub(crate) fn script(cwd: &str, body: &str) -> Result<String, String> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // SAFETY: getuid has no failure mode.
    let uid = unsafe { libc::getuid() };
    let dir = std::env::temp_dir().join(format!("hangar-{uid}"));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    // Ours, a real folder, and no one else's to write in: else another user could swap the script.
    let m = std::fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
    if !m.is_dir() || m.uid() != uid || m.permissions().mode() & 0o077 != 0 {
        return Err("unsupported_path".into());
    }
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = dir.join(format!("resume-{}-{nanos}-{n}", std::process::id()));
    let text = path.to_string_lossy().into_owned();
    if !text.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
        return Err("unsupported_path".into());
    }
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o700).open(&path).map_err(|e| e.to_string())?;
    write!(f, "#!/bin/sh\nrm -f -- \"$0\"\ncd {} || exit 1\n{body}\n", sh_quote(cwd)).map_err(|e| e.to_string())?;
    Ok(text)
}

/// A new Terminal window running the script at `path` (see `script`): only the path is typed.
pub(crate) fn terminal_run(path: &str) -> Result<(), String> {
    run_or_remove(path, osascript_ok(&format!("tell application \"Terminal\"\ndo script {}\nactivate\nend tell", as_string(path))))
}

/// A new iTerm2 window running the script at `path` (see `script`) as its command, typing nothing.
pub(crate) fn iterm_run(path: &str) -> Result<(), String> {
    run_or_remove(path, osascript_ok(&format!("tell application \"iTerm\"\ncreate window with default profile command {}\nactivate\nend tell", as_string(path))))
}

/// A script the app wasn't driven to run (it may not be driven, say) removes nothing itself: it goes here.
fn run_or_remove(path: &str, r: Result<(), String>) -> Result<(), String> {
    if r.is_err() {
        let _ = std::fs::remove_file(path);
    }
    r
}

/// Brings forward the iTerm2 session on `tty`, if iTerm2 runs and has it (asking a stopped iTerm2 would start it).
pub(crate) fn iterm_focus(tty: &str) -> bool {
    let script = format!(
        "if application \"iTerm\" is running then\ntell application \"iTerm\"\nrepeat with w in windows\nrepeat with t in tabs of w\nrepeat with s in sessions of t\nif tty of s is {} then\nselect w\nselect t\nselect s\nactivate\nreturn \"ok\"\nend if\nend repeat\nend repeat\nend repeat\nend tell\nend if\nreturn \"missing\"",
        as_string(&format!("/dev/{tty}"))
    );
    osascript(&script).trim() == "ok"
}

/// Brings an app forward by its bundle.
pub(crate) fn activate(bundle: &str) -> bool {
    run(&OPEN, &["-a", bundle], T).ok
}

/// The terminal app `pid` runs under: the first of its ancestors that is one ("terminal", "iterm", "ghostty",
/// "wezterm", "herdr"); None under none of them.
pub(crate) fn host_app(pid: u32) -> Option<&'static str> {
    const APPS: [(&str, &str); 5] = [("/Terminal.app/", "terminal"), ("/iTerm.app/", "iterm"), ("/Ghostty.app/", "ghostty"), ("/WezTerm.app/", "wezterm"), ("herdr", "herdr")];
    let parents: HashMap<u32, u32> = crate::proc::parents().into_iter().collect();
    let mut chain = vec![];
    let mut p = pid;
    while let Some(&q) = parents.get(&p).filter(|&&q| q != p && q > 1 && chain.len() < 64) {
        chain.push(q);
        p = q;
    }
    if chain.is_empty() {
        return None;
    }
    let list = chain.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    let comm: HashMap<u32, String> = run("ps", &["-o", "pid=,comm=", "-p", &list], T)
        .out
        .lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, comm) = l.split_once(' ')?;
            Some((pid.parse().ok()?, comm.trim().to_string()))
        })
        .collect();
    chain.iter().find_map(|p| APPS.iter().find(|(pat, _)| comm.get(p).is_some_and(|c| c.contains(pat))).map(|(_, id)| *id))
}

fn tab_script(tty: &str, body: &str) -> String {
    format!(
        "tell application \"Terminal\"\nrepeat with w in windows\nrepeat with t in tabs of w\nif tty of t is {} then\n{body}\nreturn \"ok\"\nend if\nend repeat\nend repeat\nend tell\nreturn \"missing\"",
        as_string(&format!("/dev/{tty}"))
    )
}

fn osascript(script: &str) -> String {
    run(&OSASCRIPT, &["-e", script], T).out
}

/// osascript for an action: its error when it fails (an app not allowed to be driven, say).
fn osascript_ok(script: &str) -> Result<(), String> {
    let o = run(&OSASCRIPT, &["-e", script], T);
    if o.ok { Ok(()) } else { Err(Some(o.err.trim().to_string()).filter(|e| !e.is_empty()).unwrap_or_else(|| "osascript failed".into())) }
}

impl Platform for MacOs {
    fn caps(&self) -> Caps {
        Caps { tabs: true, focus: true }
    }

    fn data_dir(&self, home: &Path) -> PathBuf {
        home.join("Library/Application Support/Hangar")
    }

    fn claude_candidates(&self, home: &Path) -> Vec<PathBuf> {
        vec![home.join(".local/bin/claude"), home.join(".claude/local/claude"), "/opt/homebrew/bin/claude".into(), "/usr/local/bin/claude".into()]
    }

    fn which_claude(&self) -> (String, Vec<String>) {
        (std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into()), vec!["-lc".into(), "command -v claude".into()])
    }

    fn tabs(&self) -> HashMap<String, Tab> {
        let lead = regex::Regex::new(r"^[^\p{L}\p{N}]+").unwrap();
        osascript(TABS_SCRIPT)
            .lines()
            .filter_map(|line| {
                let mut f = line.split('\t');
                let tty = f.next().filter(|t| !t.is_empty())?;
                let busy = f.next() == Some("true");
                let title = lead.replace(f.next().unwrap_or(""), "").trim().to_string();
                Some((tty.trim_start_matches("/dev/").to_string(), Tab { busy, title }))
            })
            .collect()
    }

    fn ttys(&self, pids: &[u32]) -> HashMap<u32, String> {
        let list = pids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        run("ps", &["-o", "pid=,tty=", "-p", &list], T)
            .out
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                Some((f.next()?.parse().ok()?, f.next()?.to_string()))
            })
            .collect()
    }

    fn focus(&self, tty: &str) -> bool {
        osascript(&tab_script(tty, "set selected of t to true\nset index of w to 1\nactivate")).trim() == "ok"
    }

    // The helper in the session's folder, then the login shell there, which stays once claude exits.
    fn open(&self, cwd: &str, argv: &[String]) -> Result<(), String> {
        let line: Vec<String> = argv.iter().map(|a| sh_quote(a)).collect();
        let shell = if LOGIN_SHELL.is_empty() { "\"${SHELL:-/bin/zsh}\"".to_string() } else { sh_quote(&LOGIN_SHELL) };
        let path = script(cwd, &format!("{}\nexec {shell} -l", line.join(" ")))?;
        terminal_run(&path)
    }

    // The tab is back at its shell prompt; exiting the shell lets Terminal close it.
    fn exit_tab(&self, tty: &str, only_if_idle: bool) {
        let body = if only_if_idle { "if busy of t is false then do script \"exit\" in t" } else { "do script \"exit\" in t" };
        osascript(&tab_script(tty, body));
    }

    // Footprint (not RSS) because most of these processes live in the compressor/swap.
    fn memory_mb(&self, pids: &[u32]) -> HashMap<u32, f64> {
        if pids.is_empty() {
            return HashMap::new();
        }
        let args: Vec<String> = pids.iter().flat_map(|p| ["-p".to_string(), p.to_string()]).collect();
        let out = run("footprint", &args.iter().map(String::as_str).collect::<Vec<_>>(), T).out;
        let re = regex::Regex::new(r"\[(\d+)\]:.*?Footprint: ([\d.]+) (KB|MB|GB)").unwrap();
        re.captures_iter(&out)
            .filter_map(|m| {
                let unit = match &m[3] { "KB" => 1.0 / 1024.0, "MB" => 1.0, _ => 1024.0 };
                Some((m[1].parse().ok()?, m[2].parse::<f64>().ok()? * unit))
            })
            .collect()
    }
}

/// A child that answers for its own privacy permissions, with piped stdout and stderr.
pub(crate) struct Disclaimed {
    pub pid: libc::pid_t,
    pub stdin: Option<File>,
    pub stdout: File,
    pub stderr: File,
}

extern "C" {
    // Public since macOS 10.15, missing from the libc crate.
    fn posix_spawn_file_actions_addchdir_np(actions: *mut libc::posix_spawn_file_actions_t, path: *const libc::c_char) -> libc::c_int;
}

fn cstring(s: &OsStr) -> Option<CString> {
    CString::new(s.as_bytes()).ok()
}

/// (read end, write end), neither inherited by default.
fn pipe() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return None;
    }
    let ends = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    for fd in fds {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Some(ends)
}

/// Spawns `cmd` (program, args, environment changes and directory) as its own responsible process. None when that can't
/// be done, the private call included: it is looked up at runtime so a macOS without it costs only the attribution.
/// Command can't carry the attribute, so this is posix_spawn by hand, with the same signal setup Command gives a child.
pub(crate) fn spawn_disclaimed(cmd: &Command, piped_stdin: bool) -> Option<Disclaimed> {
    let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_spawnattrs_setdisclaim".as_ptr()) };
    if sym.is_null() {
        return None;
    }
    let set_disclaim: unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int = unsafe { std::mem::transmute(sym) };

    let argv = std::iter::once(cmd.get_program()).chain(cmd.get_args()).map(cstring).collect::<Option<Vec<_>>>()?;
    let mut vars: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    for (k, v) in cmd.get_envs() {
        match v {
            Some(v) => vars.insert(k.to_owned(), v.to_owned()),
            None => vars.remove(k),
        };
    }
    let envp = vars.iter().map(|(k, v)| cstring(&[k.as_os_str(), v.as_os_str()].join(OsStr::new("=")))).collect::<Option<Vec<_>>>()?;
    let dir = match cmd.get_current_dir() {
        Some(d) => Some(cstring(d.as_os_str())?),
        None => None,
    };
    let as_ptrs = |v: &[CString]| v.iter().map(|s| s.as_ptr() as *mut libc::c_char).chain([std::ptr::null_mut()]).collect::<Vec<_>>();
    let (c_argv, c_envp) = (as_ptrs(&argv), as_ptrs(&envp));

    let child_in = if piped_stdin { Some(pipe()?) } else { None };
    let (out_r, out_w) = pipe()?;
    let (err_r, err_w) = pipe()?;

    let mut pid = 0;
    let spawned = unsafe {
        let mut attr: libc::posix_spawnattr_t = std::ptr::null_mut();
        let mut actions: libc::posix_spawn_file_actions_t = std::ptr::null_mut();
        if libc::posix_spawnattr_init(&mut attr) != 0 {
            return None;
        }
        if libc::posix_spawn_file_actions_init(&mut actions) != 0 {
            libc::posix_spawnattr_destroy(&mut attr);
            return None;
        }
        let spawned = (|| {
            let ok = |rc: libc::c_int| (rc == 0).then_some(());
            let (mut no_signals, mut sigpipe) = (0, 0);
            libc::sigemptyset(&mut no_signals);
            libc::sigemptyset(&mut sigpipe);
            libc::sigaddset(&mut sigpipe, libc::SIGPIPE);
            ok(libc::posix_spawnattr_setsigmask(&mut attr, &no_signals))?;
            ok(libc::posix_spawnattr_setsigdefault(&mut attr, &sigpipe))?;
            let flags = libc::POSIX_SPAWN_SETSIGMASK | libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_CLOEXEC_DEFAULT;
            ok(libc::posix_spawnattr_setflags(&mut attr, flags as libc::c_short))?;
            ok(set_disclaim(&mut attr, 1))?;
            if let Some(d) = &dir {
                ok(posix_spawn_file_actions_addchdir_np(&mut actions, d.as_ptr()))?;
            }
            match &child_in {
                Some((r, _)) => ok(libc::posix_spawn_file_actions_adddup2(&mut actions, r.as_raw_fd(), 0))?,
                None => ok(libc::posix_spawn_file_actions_addopen(&mut actions, 0, c"/dev/null".as_ptr(), libc::O_RDONLY, 0))?,
            }
            ok(libc::posix_spawn_file_actions_adddup2(&mut actions, out_w.as_raw_fd(), 1))?;
            ok(libc::posix_spawn_file_actions_adddup2(&mut actions, err_w.as_raw_fd(), 2))?;
            ok(libc::posix_spawnp(&mut pid, c_argv[0], &actions, &attr, c_argv.as_ptr(), c_envp.as_ptr()))
        })();
        libc::posix_spawn_file_actions_destroy(&mut actions);
        libc::posix_spawnattr_destroy(&mut attr);
        spawned
    };
    spawned?;
    Some(Disclaimed { pid, stdin: child_in.map(|(_, w)| File::from(w)), stdout: File::from(out_r), stderr: File::from(err_r) })
}

/// Waits for a spawned child and kills it past the timeout (then None, as `run_with` does).
pub(crate) fn wait(pid: libc::pid_t, timeout: Duration) -> Option<ExitStatus> {
    // A blocking wait on a thread, not a polling loop: the caller learns of the exit as soon as it happens.
    let (done, exited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut status = 0;
        let reaped = loop {
            match unsafe { libc::waitpid(pid, &mut status, 0) } {
                -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                -1 => break None,
                _ => break Some(ExitStatus::from_raw(status)),
            }
        };
        let _ = done.send(reaped);
    });
    exited.recv_timeout(timeout).unwrap_or_else(|_| {
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let _ = exited.recv();
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proc::{command, run_disclaimed};

    fn responsible_for(pid: libc::pid_t) -> libc::pid_t {
        let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"responsibility_get_pid_responsible_for_pid".as_ptr()) };
        assert!(!sym.is_null());
        let f: unsafe extern "C" fn(libc::pid_t) -> libc::pid_t = unsafe { std::mem::transmute(sym) };
        unsafe { f(pid) }
    }

    #[test]
    fn a_disclaimed_child_answers_for_itself_and_a_plain_one_does_not() {
        let mut sleep = Command::new("/bin/sleep");
        sleep.arg("5");
        let d = spawn_disclaimed(&sleep, false).expect("spawned");
        assert_eq!(responsible_for(d.pid), d.pid);
        assert!(wait(d.pid, Duration::from_millis(1)).is_none(), "killed at the timeout");

        let mut plain = sleep.spawn().unwrap();
        assert_ne!(responsible_for(plain.id() as libc::pid_t), plain.id() as libc::pid_t);
        plain.kill().unwrap();
        plain.wait().unwrap();
    }

    #[test]
    fn a_disclaimed_run_keeps_stdin_stdout_stderr_cwd_env_and_exit_code() {
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        std::env::set_var("HANGAR_TEST_GONE", "still here");
        let mut cmd = command("/bin/sh");
        cmd.args(["-c", "cat; pwd; echo \"$KEPT[$HANGAR_TEST_GONE]\"; echo oops >&2; exit 3"]).current_dir(&dir).env("KEPT", "kept").env_remove("HANGAR_TEST_GONE");
        let out = run_disclaimed(&mut cmd, Some("typed\n"), Duration::from_secs(10));
        assert_eq!(out.out, format!("typed\n{}\nkept[]\n", dir.display()));
        assert_eq!(out.err, "exit 3: oops");
        assert!(!out.ok);
    }

    #[test]
    fn a_program_that_cannot_start_falls_back_and_reports_missing() {
        let out = run_disclaimed(&mut command("/nonexistent/claude"), None, Duration::from_secs(5));
        assert!(out.missing);
    }
}
