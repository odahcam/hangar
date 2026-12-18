// Child processes and the process table, the same on every OS.
use std::io::{Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
use wait_timeout::ChildExt;

pub struct Output {
    pub ok: bool,
    pub out: String,
    pub err: String,
    /// The binary could not be started at all (not installed).
    pub missing: bool,
}

/// What Claude Code sets for the processes it runs. Hangar inherits them when it was started from a Claude Code
/// session, and a `claude` that sees them takes itself for that session's child: it writes no transcript of its own.
/// Only these go; the user's own CLAUDE_CODE_* settings (CLAUDE_CODE_GIT_BASH_PATH and the like) stay.
pub const SESSION_ENV: &[&str] = &[
    "CLAUDECODE", "CLAUDE_PID", "CLAUDE_CODE_CHILD_SESSION", "CLAUDE_CODE_SESSION_ID", "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_ENTRYPOINT", "CLAUDE_CODE_BRIDGE_SESSION_ID", "CLAUDE_CODE_BRIDGE_MCP_CARRIER",
    "CLAUDE_CODE_MESSAGING_SOCKET", "CLAUDE_CODE_MESSAGING_TOKEN",
];

/// How the terminal Hangar may have been started from looks (an agent's tool shell sets NO_COLOR, another terminal
/// its TERM_PROGRAM). A tab that inherits Hangar's environment would resume the session without color, or as if in
/// that terminal; the new tab describes itself.
#[cfg_attr(not(windows), allow(dead_code))] // macOS tabs get Terminal's environment, not Hangar's
pub const TERMINAL_ENV: &[&str] = &["NO_COLOR", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"];

/// A command for `bin`, without the environment of a Claude Code session Hangar may have been started from.
/// A `.js` path runs under `node`, so the test fakes in test/bin work on every OS (Windows can't exec a shebang script).
pub fn command(bin: &str) -> Command {
    let mut c = if bin.ends_with(".js") {
        let mut c = Command::new("node");
        c.arg(bin);
        c
    } else {
        Command::new(bin)
    };
    for k in SESSION_ENV {
        c.env_remove(k);
    }
    c
}

/// Runs a helper binary to completion; never fails: callers read ok/out/err.
pub fn run(bin: &str, args: &[&str], timeout: Duration) -> Output {
    run_with(command(bin).args(args), None, timeout)
}

pub fn run_with(cmd: &mut Command, stdin: Option<&str>, timeout: Duration) -> Output {
    cmd.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    no_window(cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Output { ok: false, out: String::new(), err: e.to_string(), missing: e.kind() == std::io::ErrorKind::NotFound },
    };
    let input = stdin.zip(child.stdin.take()).map(|(text, p)| (text, Box::new(p) as Box<dyn Write + Send>));
    let stdout = child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>);
    let stderr = child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>);
    finish(input, stdout, stderr, || match child.wait_timeout(timeout) {
        Ok(Some(s)) => Some(s),
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    })
}

/// `run_with` for `claude` and the user's login shell, whose file access is not Hangar's: on macOS a child otherwise
/// answers to Hangar for privacy permissions, and the dialog names Hangar for what they do.
pub fn run_disclaimed(cmd: &mut Command, stdin: Option<&str>, timeout: Duration) -> Output {
    #[cfg(target_os = "macos")]
    if let Some(p) = crate::platform::macos::spawn_disclaimed(cmd, stdin.is_some()) {
        let input = stdin.zip(p.stdin).map(|(text, f)| (text, Box::new(f) as Box<dyn Write + Send>));
        let pid = p.pid;
        return finish(input, Some(Box::new(p.stdout)), Some(Box::new(p.stderr)), || crate::platform::macos::wait(pid, timeout));
    }
    run_with(cmd, stdin, timeout)
}

fn finish(
    input: Option<(&str, Box<dyn Write + Send>)>,
    stdout: Option<Box<dyn Read + Send>>,
    stderr: Option<Box<dyn Read + Send>>,
    wait: impl FnOnce() -> Option<ExitStatus>,
) -> Output {
    if let Some((text, mut pipe)) = input {
        let text = text.to_owned();
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        });
    }
    // Pipes are drained on threads so a chatty child can't fill them and stall before the timeout.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut s);
            }
            s
        })
    };
    let out = drain(stdout);
    let err = drain(stderr);
    let status = wait();
    let (out, mut err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    match status {
        Some(s) if !s.success() => err = format!("exit {}: {}", s.code().unwrap_or(-1), err.trim()),
        None => err = format!("timeout/killed: {}", err.trim()),
        _ => {}
    }
    Output { ok: status.is_some_and(|s| s.success()), out, err, missing: false }
}

/// Helpers run from a GUI app must not flash a console window on Windows.
#[cfg(windows)]
pub fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
pub fn no_window(_: &mut Command) {}

pub fn alive(pid: u32) -> bool {
    let mut sys = System::new();
    let p = Pid::from_u32(pid);
    sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::new());
    sys.process(p).is_some_and(|p| !matches!(p.status(), sysinfo::ProcessStatus::Zombie | sysinfo::ProcessStatus::Dead))
}

/// Asks the process to quit, so Claude Code can finish its writes and end its remote control session: SIGTERM where
/// there are signals, Ctrl+Break to its console on Windows.
pub fn terminate(pid: u32) {
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGTERM);
    }
    #[cfg(windows)]
    if !crate::platform::windows::ctrl_break(pid) {
        kill(pid);
    }
}

/// Ends the process outright (TerminateProcess on Windows): for one that didn't quit when asked.
#[cfg(windows)]
pub fn kill(pid: u32) {
    {
        let mut sys = System::new();
        let p = Pid::from_u32(pid);
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[p]), true, ProcessRefreshKind::new());
        if let Some(p) = sys.process(p) {
            p.kill();
        }
    }
}

/// (pid, parent pid) for every process.
pub fn parents() -> Vec<(u32, u32)> {
    let mut sys = System::new();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
    sys.processes().iter().filter_map(|(pid, p)| Some((pid.as_u32(), p.parent()?.as_u32()))).collect()
}

/// The name of a process running under `pid` (a child, or a child's child), if any; a console host doesn't count.
pub fn descendant(pid: u32) -> Option<String> {
    descendants(pid, false).into_iter().next().map(|(name, _)| name)
}

/// Whether a process running under `pid` has `word` among its arguments.
pub fn descendant_with(pid: u32, word: &str) -> bool {
    descendants(pid, true).iter().any(|(_, args)| args.iter().any(|a| a == word))
}

/// The processes running under `pid` but console hosts: name and, with `cmd`, arguments.
fn descendants(pid: u32, cmd: bool) -> Vec<(String, Vec<String>)> {
    let mut sys = System::new();
    let kind = if cmd { ProcessRefreshKind::new().with_cmd(sysinfo::UpdateKind::Always) } else { ProcessRefreshKind::new() };
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
    let procs = sys.processes();
    let under = |mut p: u32| {
        for _ in 0..64 {
            match procs.get(&Pid::from_u32(p)).and_then(|x| x.parent()) {
                Some(q) if q.as_u32() == pid => return true,
                Some(q) if q.as_u32() != p => p = q.as_u32(),
                _ => return false,
            }
        }
        false
    };
    procs
        .iter()
        .filter(|(p, x)| under(p.as_u32()) && !x.name().to_string_lossy().eq_ignore_ascii_case("conhost.exe"))
        .map(|(_, x)| (x.name().to_string_lossy().into_owned(), x.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect()))
        .collect()
}

/// (total RAM, swap in use), in MB.
pub fn memory_totals() -> (f64, f64) {
    let mut sys = System::new();
    sys.refresh_memory();
    (sys.total_memory() as f64 / 1048576.0, sys.used_swap() as f64 / 1048576.0)
}
