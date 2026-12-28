mod instance;

use crate::i18n::{is_zh, tr};
use crate::mcp::{LiveStateReader, McpServer, load_monitor_html};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 256 * 1024;
const TOKEN_BYTES: usize = 24;

fn console_url(port: u16, token: &str) -> String {
    format!("http://127.0.0.1:{port}/?token={token}")
}

struct WebTools {
    live: LiveStateReader,
    server: Mutex<McpServer>,
}

pub struct RunningWebServer {
    pub addr: SocketAddr,
    pub token: String,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RunningWebServer {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn auth_url(&self) -> String {
        console_url(self.addr.port(), &self.token)
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // 主动发一次空连接唤醒阻塞在 accept 上的监听线程
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for RunningWebServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// 启动本地 Web 控制台监听（仅绑定 127.0.0.1，强制随机 Token 鉴权 + 防跨站校验）
pub fn start_web_server(port: u16, mcp_server: McpServer) -> Result<RunningWebServer, String> {
    let bind_addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&bind_addr)
        .map_err(|e| format!("Failed to bind local Web UI on {bind_addr}: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("Failed to inspect bound address: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Failed to configure listener: {e}"))?;

    let token = generate_session_token();
    let shutdown = Arc::new(AtomicBool::new(false));
    let state = Arc::new(WebTools {
        live: mcp_server.live_reader(),
        server: Mutex::new(mcp_server),
    });

    let shutdown_clone = Arc::clone(&shutdown);
    let token_clone = token.clone();
    let port_actual = addr.port();

    let handle = thread::spawn(move || {
        while !shutdown_clone.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _peer)) => {
                    if shutdown_clone.load(Ordering::Relaxed) {
                        break;
                    }
                    let state_ref = Arc::clone(&state);
                    let tok = token_clone.clone();
                    thread::spawn(move || {
                        handle_connection(stream, &state_ref, &tok, port_actual);
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(25));
                }
                Err(_) => {
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }
    });

    Ok(RunningWebServer {
        addr,
        token,
        shutdown,
        handle: Some(handle),
    })
}

/// 前台运行 `devreaper ui` 本地 Web 控制台，支持自动打开浏览器与 Ctrl+C 优雅退出
pub fn run_web_ui(port: u16, no_open: bool) -> Result<(), String> {
    let lease = match instance::claim().map_err(|e| e.to_string())? {
        instance::Instance::Start(lease) => lease,
        instance::Instance::Reuse { port: active, url } => {
            if port != 0 && port != active {
                if is_zh() {
                    eprintln!("控制台已在端口 {active} 运行，未另开端口 {port}。");
                } else {
                    eprintln!("Console already running on port {active}. Port {port} was not opened.");
                }
            }
            println!(
                "{}\n  {url}",
                tr("复用已启动的 DevReaper 控制台", "Reusing the running DevReaper console")
            );
            if !no_open {
                open_console(&url);
            }
            return Ok(());
        }
    };
    let mut server = start_web_server(port, McpServer::default_server())?;
    let term = Arc::new(AtomicBool::new(false));
    crate::platform::register_term_signal(Arc::clone(&term));
    lease.publish(&server).map_err(|e| e.to_string())?;
    let url = server.auth_url();

    if is_zh() {
        println!("devreaper Web 控制台已启动（仅限本机 127.0.0.1 访问）：");
        println!("  地址: {url}");
        if let Ok(dev_html) = std::env::var("DEVREAPER_APP_HTML")
            && !dev_html.trim().is_empty()
        {
            println!("  热更新: 已启用（实时读取 {dev_html}，文件变更自动刷新页面）");
        }
        println!("  提示: 按 Ctrl+C 停止服务；关闭终端后服务会自动退出。");
    } else {
        println!("devreaper Web Console is running (localhost 127.0.0.1 only):");
        println!("  URL:  {url}");
        if let Ok(dev_html) = std::env::var("DEVREAPER_APP_HTML")
            && !dev_html.trim().is_empty()
        {
            println!("  Dev:  Live reload enabled ({dev_html})");
        }
        println!("  Tip:  Press Ctrl+C to stop the server.");
    }

    if !no_open {
        open_console(&url);
    }

    // This runs outside request handling. Never run the system-wide guard from the UI.
    let mut next_task_expiry = std::time::Instant::now();
    while !term.load(Ordering::Relaxed) {
        if std::time::Instant::now() >= next_task_expiry {
            if crate::config::Config::data_dir().join("tasks").is_dir() {
                crate::cleaner::QuarantineStore::default_store().purge_expired_tasks();
            }
            next_task_expiry = std::time::Instant::now() + Duration::from_secs(120);
        }
        thread::sleep(Duration::from_millis(100));
    }

    server.stop();
    if is_zh() {
        println!("\ndevreaper Web 控制台已停止。");
    } else {
        println!("\ndevreaper Web Console stopped.");
    }
    Ok(())
}

fn open_console(url: &str) {
    if let Err(err) = crate::platform::launch_console_browser(url) {
        if is_zh() {
            eprintln!("自动打开浏览器失败（请手动复制上方链接访问）: {err}");
        } else {
            eprintln!("Could not open browser automatically (open the URL above manually): {err}");
        }
    }
}

fn handle_connection(
    stream: TcpStream,
    tools: &WebTools,
    token: &str,
    port: u16,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_nonblocking(false);

    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut writer = stream;

    let mut request_line = String::new();
    match reader.read_line(&mut request_line) {
        Ok(0) | Err(_) => return,
        Ok(_) => {}
    }
    if request_line.len() > MAX_HEADER_BYTES {
        write_response(&mut writer, 431, "text/plain; charset=utf-8", b"Request header too large", &[]);
        return;
    }

    let parts: Vec<&str> = request_line.trim_end_matches(['\r', '\n']).split_whitespace().collect();
    if parts.len() < 2 {
        write_response(&mut writer, 400, "text/plain; charset=utf-8", b"Bad Request", &[]);
        return;
    }
    let method = parts[0];
    let target = parts[1];

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut header_bytes = request_line.len();
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                header_bytes += n;
                if header_bytes > MAX_HEADER_BYTES {
                    write_response(&mut writer, 431, "text/plain; charset=utf-8", b"Header too large", &[]);
                    return;
                }
                let trimmed = line.trim_end_matches(['\r', '\n']);
                if trimmed.is_empty() {
                    break;
                }
                if let Some((k, v)) = trimmed.split_once(':') {
                    headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                }
            }
        }
    }

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };

    if method == "GET" && path == "/api/health" {
        let body = json!({
            "ok": true,
            "service": "devreaper-web",
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
        })
        .to_string();
        write_response(&mut writer, 200, "application/json; charset=utf-8", body.as_bytes(), &[]);
        return;
    }

    // Keep native new-tab and middle-click behavior. Only redirect to a
    // freshly verified loopback listener, never to a supplied URL.
    if method == "GET" && path == "/api/open-port" {
        let cookie = headers
            .get("cookie")
            .and_then(|c| extract_cookie(c, "devreaper_token"));
        if !cookie.as_deref().is_some_and(|t| ct_eq(t, token))
            || headers
                .get("sec-fetch-site")
                .is_some_and(|s| s != "same-origin")
            || headers
                .get("sec-fetch-mode")
                .is_some_and(|m| m != "navigate")
            || ["purpose", "sec-purpose"]
                .iter()
                .any(|key| headers.get(*key).is_some_and(|v| v.contains("prefetch")))
        {
            write_response(&mut writer, 403, "text/plain", b"Forbidden", &[]);
            return;
        }
        let selected = (|| {
            Some(crate::scanner::ports::OpenTarget {
                pid: extract_query_param(query, "pid")?.parse().ok()?,
                port: extract_query_param(query, "port")?.parse().ok()?,
                address: extract_query_param(query, "address")?.parse().ok()?,
                started_at: extract_query_param(query, "started_at")?.parse().ok()?,
            })
        })();
        let Some(selected) = selected else {
            write_response(&mut writer, 400, "text/plain", b"Invalid listener", &[]);
            return;
        };
        // A localhost console must not forward its cookie to another localhost port.
        if selected.address.is_ipv4() && headers.get("host") != Some(&format!("127.0.0.1:{port}")) {
            write_response(&mut writer, 403, "text/plain", b"Forbidden", &[]);
            return;
        }
        let lang = extract_query_param(query, "locale")
            .and_then(|s| crate::i18n::Lang::parse(&s))
            .unwrap_or_else(crate::i18n::current_lang);
        match crate::i18n::with_lang_override(lang, || selected.verified_url()) {
            Ok(url) => write_response(
                &mut writer,
                302,
                "text/plain",
                b"",
                &[("Location", &url), ("Referrer-Policy", "no-referrer")],
            ),
            Err(msg) => write_response(
                &mut writer,
                409,
                "text/plain; charset=utf-8",
                msg.as_bytes(),
                &[],
            ),
        }
        return;
    }

    if method == "GET" && path == "/api/dev-version" {
        let header_tok = headers.get("x-devreaper-token").map(String::as_str);
        let cookie_tok = headers
            .get("cookie")
            .and_then(|c| extract_cookie(c, "devreaper_token"));
        let authed = header_tok.is_some_and(|t| ct_eq(t, token))
            || cookie_tok.as_deref().is_some_and(|t| ct_eq(t, token));
        if !authed {
            write_response(&mut writer, 403, "application/json; charset=utf-8", b"{\"error\":\"Forbidden\"}", &[]);
            return;
        }
        let mtime = dev_html_mtime_ms();
        let body = json!({
            "dev": mtime.is_some(),
            "mtime_ms": mtime.map(|n| n.to_string()),
        })
        .to_string();
        write_response(&mut writer, 200, "application/json; charset=utf-8", body.as_bytes(), &[]);
        return;
    }

    if method == "GET" && (path == "/" || path == "/index.html") {
        let query_tok = extract_query_param(query, "token");
        let cookie_tok = headers
            .get("cookie")
            .and_then(|c| extract_cookie(c, "devreaper_token"));

        let authed = query_tok.as_deref().is_some_and(|t| ct_eq(t, token))
            || cookie_tok.as_deref().is_some_and(|t| ct_eq(t, token));
        if !authed {
            let msg = b"403 Forbidden: missing or invalid devreaper session token. Open the URL printed by `devreaper ui`.";
            write_response(&mut writer, 403, "text/plain; charset=utf-8", msg, &[]);
            return;
        }

        let html = inject_web_bootstrap(&load_monitor_html(), token);
        let set_cookie = format!("devreaper_token={token}; HttpOnly; SameSite=Strict; Path=/");
        let csp = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data: blob:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'";
        write_response(
            &mut writer,
            200,
            "text/html; charset=utf-8",
            html.as_bytes(),
            &[
                ("Set-Cookie", set_cookie.as_str()),
                ("Content-Security-Policy", csp),
                ("X-Frame-Options", "DENY"),
            ],
        );
        return;
    }

    if method == "POST" && path == "/api/tool" {
        // 1. 严格校验 Origin，防止恶意网页跨站攻击本机端口
        if let Some(origin) = headers.get("origin") {
            let allowed_ip = format!("http://127.0.0.1:{port}");
            let allowed_host = format!("http://localhost:{port}");
            if origin != &allowed_ip && origin != &allowed_host {
                let err = json!({ "isError": true, "structuredContent": { "ok": false, "message": "Forbidden origin" } }).to_string();
                write_response(&mut writer, 403, "application/json; charset=utf-8", err.as_bytes(), &[]);
                return;
            }
        }

        // 2. 强制自定义鉴权头（同时防御无 Origin 的 CSRF 请求）
        let req_tok = headers.get("x-devreaper-token").map(String::as_str).unwrap_or("");
        if !ct_eq(req_tok, token) {
            let err = json!({ "isError": true, "structuredContent": { "ok": false, "message": "Unauthorized token" } }).to_string();
            write_response(&mut writer, 403, "application/json; charset=utf-8", err.as_bytes(), &[]);
            return;
        }

        let content_len: usize = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if content_len > MAX_BODY_BYTES {
            let err = json!({ "isError": true, "structuredContent": { "ok": false, "message": "Payload too large" } }).to_string();
            write_response(&mut writer, 413, "application/json; charset=utf-8", err.as_bytes(), &[]);
            return;
        }

        let mut body_buf = vec![0u8; content_len];
        if content_len > 0 && reader.read_exact(&mut body_buf).is_err() {
            let err = json!({ "isError": true, "structuredContent": { "ok": false, "message": "Incomplete request body" } }).to_string();
            write_response(&mut writer, 400, "application/json; charset=utf-8", err.as_bytes(), &[]);
            return;
        }

        let payload: Value = match serde_json::from_slice(&body_buf) {
            Ok(v) => v,
            Err(_) => {
                let err = json!({ "isError": true, "structuredContent": { "ok": false, "message": "Invalid JSON payload" } }).to_string();
                write_response(&mut writer, 400, "application/json; charset=utf-8", err.as_bytes(), &[]);
                return;
            }
        };

        let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let args = payload
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));

        // A browser reload can arrive while the previous request is scanning.
        // Serve the disk summary immediately and let the host scan join the queue.
        let result = if name == "get_live_state" && args["include_sessions"] == false {
            tools.live.get_live_state(&args)
        } else if name == "pick_project_root" {
            // Keep the console responsive while the user is in the system dialog.
            crate::mcp::pick_project_root(&args)
        } else if name == "open_local_port" {
            crate::mcp::open_local_port(&args)
        } else {
            let mut guard = tools.server.lock().unwrap_or_else(|e| e.into_inner());
            guard.call_tool(name, &args)
        };
        let resp_body = result.to_string();
        write_response(
            &mut writer,
            200,
            "application/json; charset=utf-8",
            resp_body.as_bytes(),
            &[],
        );
        return;
    }

    write_response(&mut writer, 404, "text/plain; charset=utf-8", b"Not Found", &[]);
}

fn dev_html_mtime_ms() -> Option<u128> {
    let raw = std::env::var("DEVREAPER_APP_HTML").ok()?;
    let path = raw.trim();
    if path.is_empty() {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    modified.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis())
}

fn inject_web_bootstrap(raw_html: &str, token: &str) -> String {
    let bootstrap = json!({
        "mode": "web",
        "apiBase": "/api",
        "token": token,
        "version": env!("CARGO_PKG_VERSION"),
        "devReload": dev_html_mtime_ms().is_some(),
    })
    .to_string()
    .replace('<', "\\u003c");
    let snippet = format!("<script>window.__DEVREAPER_WEB__={bootstrap};</script>\n  </head>");
    if raw_html.contains("</head>") {
        raw_html.replacen("</head>", &snippet, 1)
    } else {
        format!("<script>window.__DEVREAPER_WEB__={bootstrap};</script>{raw_html}")
    }
}

fn write_response(
    writer: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    extra_headers: &[(&str, &str)],
) {
    let reason = match status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = writer.write_all(head.as_bytes());
    let _ = writer.write_all(body);
    let _ = writer.flush();
}

fn extract_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == key
        {
            return Some(v.to_string());
        }
    }
    None
}

fn extract_cookie(header: &str, name: &str) -> Option<String> {
    for part in header.split(';') {
        if let Some((k, v)) = part.trim().split_once('=')
            && k.trim() == name
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn ct_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() || ab.is_empty() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn generate_session_token() -> String {
    let mut buf = [0u8; TOKEN_BYTES];
    let filled = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok();
    if !filled {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id() as u128;
        let mut seed = nanos ^ (pid << 64) ^ 0x9e37_79b9_7f4a_7c15;
        for b in &mut buf {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (seed >> 56) as u8;
        }
    }
    let mut hex = String::with_capacity(buf.len() * 2);
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}
