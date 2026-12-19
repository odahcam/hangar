// hangar-server: the core over HTTP on 127.0.0.1, serving the web UI too. The desktop app doesn't use it (it calls
// the core in-process); it exists so the test suites and `npm start` exercise the same code in a plain browser.
// Port 0 = pick a free one; the chosen port is printed as a "HANGAR_PORT=" line on stdout.
// HTTP/1.1 is spoken here, one thread per connection for as long as it's open. tiny_http's pool counts the threads
// still waking up for a connection as idle: of several opened at once, as a browser does, one could be queued with no
// thread left for it, and its request went unanswered while the others stayed open.
use hangar_core::{Config, Hangar};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const STATIC: &[(&str, &str, &str)] = &[
    ("/", "index.html", "text/html; charset=utf-8"),
    ("/i18n.js", "i18n.js", "text/javascript; charset=utf-8"),
    ("/icon.svg", "icon.svg", "image/svg+xml"),
    ("/icon-512.png", "icon-512.png", "image/png"),
    ("/apple-touch-icon.png", "apple-touch-icon.png", "image/png"),
    ("/manifest.webmanifest", "manifest.webmanifest", "application/manifest+json"),
];
const MAX_HEAD: u64 = 64 * 1024;
const MAX_BODY: u64 = 1_000_000;

struct Request {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

struct Reply {
    status: u16,
    body: Vec<u8>,
    kind: &'static str,
}

impl Reply {
    fn json(status: u16, v: serde_json::Value) -> Reply {
        Reply { status, body: v.to_string().into_bytes(), kind: "application/json" }
    }
}

/// The connection's next request; Ok(None) once it's closed. Err(status) is answered, and the connection closed.
fn read_request(r: &mut impl BufRead) -> Result<Option<Request>, u16> {
    let mut head = r.by_ref().take(MAX_HEAD);
    let mut line = || -> Result<Option<String>, u16> {
        let mut l = String::new();
        match head.read_line(&mut l) {
            Ok(n) if n > 0 && l.ends_with('\n') => Ok(Some(l.trim_end().to_string())),
            Ok(0) => Ok(None),
            Ok(_) => Err(400),
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Err(400),
            Err(_) => Ok(None),
        }
    };
    let Some(first) = line()? else { return Ok(None) };
    let mut words = first.split(' ');
    let (Some(method), Some(url), Some("HTTP/1.1")) = (words.next(), words.next(), words.next()) else { return Err(400) };
    let mut req = Request { method: method.to_uppercase(), url: url.to_string(), headers: vec![], body: String::new() };
    loop {
        match line()? {
            Some(l) if l.is_empty() => break,
            Some(l) => {
                let (k, v) = l.split_once(':').ok_or(400u16)?;
                req.headers.push((k.to_string(), v.trim().to_string()));
            }
            None => return Err(400),
        }
    }
    // Browsers and Node send the length of what the UI and the suites post; a chunked body isn't read.
    if req.header("transfer-encoding").is_some() {
        return Err(411);
    }
    let len: u64 = req.header("content-length").map_or(Ok(0), str::parse).map_err(|_| 400u16)?;
    if len > MAX_BODY {
        return Err(413);
    }
    let mut body = vec![0; len as usize];
    r.read_exact(&mut body).map_err(|_| 400u16)?;
    req.body = String::from_utf8(body).map_err(|_| 400u16)?;
    Ok(Some(req))
}

fn write_reply(mut s: &TcpStream, r: &Reply, close: bool) -> std::io::Result<()> {
    let mut out = format!("HTTP/1.1 {} -\r\ncontent-type: {}\r\ncache-control: no-store\r\ncontent-length: {}\r\n{}\r\n",
        r.status, r.kind, r.body.len(), if close { "connection: close\r\n" } else { "" }).into_bytes();
    out.extend_from_slice(&r.body);
    s.write_all(&out)
}

struct App {
    hangar: Arc<Hangar>,
    web: PathBuf,
    hosts: [String; 2],
}

impl App {
    fn answer(&self, req: &Request) -> Reply {
        // DNS-rebinding and CSRF guard: only our own origin, and mutations need a header a cross-site form can't send.
        if !req.header("host").is_some_and(|h| self.hosts.iter().any(|o| o == h)) {
            return Reply::json(403, serde_json::json!({ "error": "host" }));
        }
        if req.method != "GET" && req.header("x-hangar") != Some("1") {
            return Reply::json(403, serde_json::json!({ "error": "csrf" }));
        }
        let path = req.url.split('?').next().unwrap_or("/");
        if let Some((_, file, kind)) = STATIC.iter().find(|(p, _, _)| *p == path) {
            return match std::fs::read(self.web.join(file)) {
                Ok(body) => Reply { status: 200, body, kind },
                Err(e) => Reply::json(500, serde_json::json!({ "error": e.to_string() })),
            };
        }
        // Tests stand in for a paired device with this header; without the env var it means nothing.
        let remote = std::env::var_os("HANGAR_TEST_REMOTE").and(req.header("x-hangar-remote-device"));
        let r = match remote {
            Some(device) => self.hangar.handle_remote(device, &req.method, path, &req.body),
            None => self.hangar.handle(&req.method, path, &req.body),
        };
        Reply::json(r.status, r.body)
    }

    fn serve(&self, s: TcpStream) {
        let _ = s.set_nodelay(true);
        let mut r = BufReader::new(&s);
        loop {
            let (reply, close) = match read_request(&mut r) {
                Ok(None) => return,
                Ok(Some(req)) => (self.answer(&req), req.header("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"))),
                Err(status) => (Reply::json(status, serde_json::json!({ "error": "http" })), true),
            };
            if write_reply(&s, &reply, close).is_err() {
                return;
            }
            if close {
                break;
            }
        }
        // Closing with something still unread resets the connection, and the answer could be lost with it.
        let _ = s.shutdown(std::net::Shutdown::Write);
        let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(1)));
        let _ = std::io::copy(&mut r.take(MAX_BODY), &mut std::io::sink());
    }
}

fn main() {
    let port: u16 = std::env::var("HANGAR_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(0);
    let web = std::env::var_os("HANGAR_WEB_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web"));
    let t0 = Instant::now();
    let hangar = Hangar::open(Config::from_env()).unwrap_or_else(|e| {
        eprintln!("hangar: {e}");
        std::process::exit(1);
    });
    hangar.spawn_background();
    // herdr restore types into the user's terminals: only when asked for by name, never beside the app by accident.
    if std::env::var_os("HANGAR_HC").is_some() {
        // The suites stand in for a start from the login item (the app's --hidden) with this.
        if cfg!(debug_assertions) && std::env::var_os("HANGAR_TEST_LOGIN").is_some() {
            hangar.restore_after_login();
        }
        hangar.spawn_herdr();
    }
    // The cloud suites point it at a local relay and identity stand-in (see cloud/link.rs, oauth.rs).
    if cfg!(debug_assertions) && std::env::var_os("HANGAR_TEST_CLOUD").is_some() {
        if let Err(e) = hangar.start_cloud() {
            eprintln!("cloud: {e}");
        }
    }

    let server = TcpListener::bind(("127.0.0.1", port)).unwrap_or_else(|e| {
        eprintln!("hangar: {e}");
        std::process::exit(1);
    });
    let port = server.local_addr().map_or(port, |a| a.port());
    let app = Arc::new(App { hangar, web, hosts: [format!("127.0.0.1:{port}"), format!("localhost:{port}")] });
    println!("HANGAR_PORT={port}");
    let _ = std::io::stdout().flush();
    eprintln!("hangar on http://127.0.0.1:{port} (scan {}ms)", t0.elapsed().as_millis());

    for s in server.incoming().flatten() {
        let app = Arc::clone(&app);
        std::thread::spawn(move || app.serve(s));
    }
}
