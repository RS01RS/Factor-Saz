//! تضمین تراز — سرور شبکهٔ محلی (LAN)
//! یک کامپیوتر «سرور شبکه» می‌شود؛ بقیهٔ کامپیوترهای همان شبکه (با برنامهٔ ویندوز یا مرورگر)
//! با نام کاربری و رمز وارد می‌شوند و اطلاعات کسب‌وکار بین همه همگام می‌شود؛ بدون نیاز به اینترنت.
//! فقط کتابخانهٔ استاندارد Rust؛ اطلاعات در «اسناد\تضمین تراز\شبکه» نگه داشته می‌شود.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PORT: u16 = 8787;
const ITER: usize = 3000;

struct Doc { rev: u64, by: u32, del: bool, data: String }
#[derive(Clone)]
struct User { uid: u32, user: String, name: String, salt: String, hash: String, admin: bool, active: bool, perms: String }

struct St {
    dir: PathBuf,
    docs: HashMap<String, Doc>,
    rev: u64,
    users: Vec<User>,
    tokens: HashMap<String, u32>,
    fails: HashMap<String, (u32, u64)>,
    loaded: bool,
}

static ST: OnceLock<Mutex<St>> = OnceLock::new();
static RUN: AtomicBool = AtomicBool::new(false);

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

fn st() -> std::sync::MutexGuard<'static, St> {
    let m = ST.get_or_init(|| Mutex::new(St { dir: PathBuf::new(), docs: HashMap::new(), rev: 0, users: vec![], tokens: HashMap::new(), fails: HashMap::new(), loaded: false }));
    match m.lock() { Ok(g) => g, Err(p) => p.into_inner() }
}

// ---------------- SHA-256 (برای رمزها) ----------------
const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
    0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
    0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
    0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2];
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut m = data.to_vec();
    let bl = (data.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 { m.push(0); }
    m.extend_from_slice(&bl.to_be_bytes());
    for ch in m.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([ch[4 * i], ch[4 * i + 1], ch[4 * i + 2], ch[4 * i + 3]]); }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) = (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let chh = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(chh).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g; g = f; f = e; e = d.wrapping_add(t1); d = c; c = b; b = a; a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) { *x = x.wrapping_add(y); }
    }
    let mut out = [0u8; 32];
    for i in 0..8 { out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes()); }
    out
}
fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{:02x}", x)).collect() }
/// همان روش برنامه: h = sha256(salt|pass) و بعد ۳۰۰۰ بار h = sha256(h+salt)
pub fn pass_hash(salt: &str, pass: &str) -> String {
    let mut h = hex(&sha256(format!("{salt}|{pass}").as_bytes()));
    for _ in 1..ITER { h = hex(&sha256(format!("{h}{salt}").as_bytes())); }
    h
}
fn rand_hex(n: usize) -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut s = String::new();
    let mut k: u64 = 0;
    while s.len() < n {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(k); h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        s.push_str(&format!("{:016x}", h.finish()));
        k += 1;
    }
    s.truncate(n);
    s
}

// ---------------- base64 (فقط برای دسترسی‌های کاربر) ----------------
const B64C: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn b64e(d: &[u8]) -> String {
    let mut o = String::new();
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(B64C[(n >> 18) as usize & 63] as char);
        o.push(B64C[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { B64C[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { B64C[n as usize & 63] as char } else { '=' });
    }
    o
}
pub fn b64d(s: &str) -> Option<Vec<u8>> {
    let mut o = Vec::new(); let mut buf = 0u32; let mut bits = 0;
    for ch in s.bytes() {
        if ch == b'=' || ch == b'\n' || ch == b'\r' || ch == b' ' { continue; }
        let v = B64C.iter().position(|&x| x == ch)? as u32;
        buf = buf << 6 | v; bits += 6;
        if bits >= 8 { bits -= 8; o.push((buf >> bits) as u8 & 0xff); }
    }
    Some(o)
}

// ---------------- ذخیره روی دیسک ----------------
fn ok_col(c: &str) -> bool { !c.is_empty() && c.len() <= 40 && c.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') }
fn ok_rid(r: &str) -> bool { !r.is_empty() && r.len() <= 80 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)) }
fn clean_txt(s: &str, n: usize) -> String { s.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).take(n).collect::<String>().trim().to_string() }

pub fn init(dir: PathBuf) {
    let mut s = st();
    if s.loaded && s.dir == dir { return; }
    let _ = std::fs::create_dir_all(dir.join("app"));
    s.dir = dir.clone(); s.docs.clear(); s.rev = 0; s.users.clear(); s.tokens.clear();
    if let Ok(t) = std::fs::read_to_string(dir.join("docs.log")) {
        for l in t.lines() {
            let p: Vec<&str> = l.splitn(6, '\t').collect();
            if p.len() < 6 { continue; }
            let rev: u64 = p[0].parse().unwrap_or(0);
            if rev > s.rev { s.rev = rev; }
            s.docs.insert(format!("{}\t{}", p[3], p[4]), Doc { rev, by: p[1].parse().unwrap_or(0), del: p[2] == "1", data: p[5].to_string() });
        }
    }
    // فشرده‌سازی دفتر (فقط آخرین نسخهٔ هر سند)
    let mut v: Vec<(&String, &Doc)> = s.docs.iter().collect();
    v.sort_by_key(|x| x.1.rev);
    let body: String = v.iter().map(|(k, d)| format!("{}\t{}\t{}\t{}\t{}\n", d.rev, d.by, if d.del { 1 } else { 0 }, k, d.data)).collect();
    let _ = std::fs::write(dir.join("docs.log.tmp"), body).and_then(|_| std::fs::rename(dir.join("docs.log.tmp"), dir.join("docs.log")));
    if let Ok(t) = std::fs::read_to_string(dir.join("users.txt")) { s.users = parse_users(&t); }
    if let Ok(t) = std::fs::read_to_string(dir.join("tokens.txt")) {
        for l in t.lines() { let p: Vec<&str> = l.split('\t').collect(); if p.len() == 2 { if let Ok(u) = p[1].parse() { s.tokens.insert(p[0].to_string(), u); } } }
    }
    s.loaded = true;
}
fn parse_users(t: &str) -> Vec<User> {
    t.lines().filter_map(|l| {
        let p: Vec<&str> = l.split('\t').collect();
        if p.len() < 8 { return None; }
        let uid: u32 = p[0].parse().ok()?;
        if uid == 0 { return None; }
        Some(User { uid, user: clean_txt(p[1], 40).to_lowercase(), name: clean_txt(p[2], 80), salt: p[3].to_string(), hash: p[4].to_string(), admin: p[5] == "1", active: p[6] != "0", perms: p[7].to_string() })
    }).collect()
}
fn save_tokens(s: &St) {
    let t: String = s.tokens.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect();
    let _ = std::fs::write(s.dir.join("tokens.txt"), t);
}
fn append_log(s: &St, lines: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(s.dir.join("docs.log")) { let _ = f.write_all(lines.as_bytes()); let _ = f.sync_data(); }
}

// ---------------- مدیریت از خود برنامه (IPC) ----------------
/// فهرست کاربران از صفحهٔ «کاربران شبکه»: هر خط uid\tuser\tname\tsalt\thash\tadmin\tactive\tpermsB64
pub fn set_users(text: &str) -> Result<usize, String> {
    let mut s = st();
    let u = parse_users(text);
    let mut seen = std::collections::HashSet::new();
    for x in &u { if x.user.is_empty() || !seen.insert(x.user.clone()) { return Err(format!("نام کاربری تکراری یا خالی: {}", x.user)); } }
    let keep: std::collections::HashSet<u32> = u.iter().filter(|x| x.active).map(|x| x.uid).collect();
    s.tokens.retain(|_, v| *v == 0 || keep.contains(v));
    s.users = u;
    let body: String = s.users.iter().map(|x| format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n", x.uid, x.user, x.name, x.salt, x.hash, if x.admin { 1 } else { 0 }, if x.active { 1 } else { 0 }, x.perms)).collect();
    std::fs::write(s.dir.join("users.txt"), body).map_err(|e| e.to_string())?;
    save_tokens(&s);
    Ok(s.users.len())
}
pub fn admin_token() -> String {
    let mut s = st();
    if let Some((k, _)) = s.tokens.iter().find(|(_, v)| **v == 0) { return k.clone(); }
    let t = rand_hex(40);
    s.tokens.insert(t.clone(), 0);
    save_tokens(&s);
    t
}
pub fn cache_file(name: &str, data: &[u8]) -> Result<(), String> {
    let s = st();
    let p = safe_app_path(&s.dir, name).ok_or("bad name")?;
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    std::fs::write(p, data).map_err(|e| e.to_string())
}
fn safe_app_path(dir: &PathBuf, name: &str) -> Option<PathBuf> {
    let n = name.trim_start_matches('/');
    if n.is_empty() || n.len() > 120 || n.contains("..") || n.contains('\\') || n.contains(':') { return None; }
    if !n.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b)) { return None; }
    Some(dir.join("app").join(n))
}
pub fn status() -> String {
    let s = st();
    format!("{}\t{}\t{}\t{}\t{}\t{}", if RUN.load(Ordering::SeqCst) { 1 } else { 0 }, PORT, addrs().join(","), s.docs.values().filter(|d| !d.del).count(),
        s.users.len(), if s.dir.join("app").join("index.html").exists() { 1 } else { 0 })
}
pub fn addrs() -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for t in ["8.8.8.8:80", "192.168.1.1:80", "192.168.0.1:80", "10.0.0.1:80", "172.16.0.1:80"] {
        if let Ok(u) = UdpSocket::bind("0.0.0.0:0") {
            if u.connect(t).is_ok() { if let Ok(a) = u.local_addr() { let ip = a.ip(); if !ip.is_loopback() && !ip.is_unspecified() { let s = ip.to_string(); if !v.contains(&s) { v.push(s); } } } }
        }
    }
    if let Ok(n) = std::env::var("COMPUTERNAME") { if !n.is_empty() { v.push(n); } }
    v
}

// ---------------- سرور HTTP ----------------
pub fn start(dir: PathBuf) -> Result<(), String> {
    init(dir.clone());
    let _ = std::fs::write(dir.join("enabled"), "1");
    if RUN.load(Ordering::SeqCst) { return Ok(()); }
    let l = TcpListener::bind(("0.0.0.0", PORT)).map_err(|e| format!("پورت {PORT} باز نشد: {e}"))?;
    RUN.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        for c in l.incoming() {
            if !RUN.load(Ordering::SeqCst) { break; }
            if let Ok(c) = c { std::thread::spawn(move || { let _ = serve(c); }); }
        }
    });
    Ok(())
}
pub fn stop(dir: PathBuf) {
    let _ = std::fs::remove_file(dir.join("enabled"));
    if RUN.swap(false, Ordering::SeqCst) { let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], PORT).into(), Duration::from_millis(500)); }
}
pub fn enabled(dir: &PathBuf) -> bool { dir.join("enabled").exists() }

pub struct Req { pub method: String, pub path: String, pub query: String, pub token: String, pub body: Vec<u8>, pub ip: String }
pub struct Res { pub code: u16, pub ctype: &'static str, pub body: Vec<u8> }
fn txt(code: u16, s: String) -> Res { Res { code, ctype: "text/plain; charset=utf-8", body: s.into_bytes() } }

fn serve(c: TcpStream) -> std::io::Result<()> { serve_with(c, route) }
fn serve_with(mut c: TcpStream, route: fn(&Req) -> Res) -> std::io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(30)))?;
    let ip = c.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let mut buf = Vec::new(); let mut tmp = [0u8; 8192];
    let he = loop {
        let n = c.read(&mut tmp)?; if n == 0 { return Ok(()); }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break p; }
        if buf.len() > 32768 { return Ok(()); }
    };
    let head = String::from_utf8_lossy(&buf[..he]).to_string();
    let mut lines = head.split("\r\n");
    let rl: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
    if rl.len() < 2 { return Ok(()); }
    let (mut clen, mut token) = (0usize, String::new());
    for l in lines {
        let (k, v) = match l.split_once(':') { Some(x) => x, None => continue };
        let k = k.trim().to_ascii_lowercase(); let v = v.trim();
        if k == "content-length" { clen = v.parse().unwrap_or(0); }
        if k == "authorization" { token = v.strip_prefix("Bearer ").unwrap_or("").to_string(); }
    }
    if clen > 200 * 1024 * 1024 { return Ok(()); }
    let mut body = buf[he + 4..].to_vec();
    while body.len() < clen { let n = c.read(&mut tmp)?; if n == 0 { break; } body.extend_from_slice(&tmp[..n]); }
    body.truncate(clen);
    let (path, query) = match rl[1].split_once('?') { Some((a, b)) => (a.to_string(), b.to_string()), None => (rl[1].to_string(), String::new()) };
    let r = if rl[0] == "OPTIONS" { Res { code: 204, ctype: "text/plain", body: vec![] } } else { route(&Req { method: rl[0].to_string(), path, query, token, body, ip }) };
    let reason = match r.code { 200 => "OK", 204 => "No Content", 401 => "Unauthorized", 403 => "Forbidden", 404 => "Not Found", 429 => "Too Many", _ => "Error" };
    let h = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Authorization, Content-Type\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Private-Network: true\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        r.code, reason, r.ctype, r.body.len());
    c.write_all(h.as_bytes())?; c.write_all(&r.body)?; c.flush()?;
    let _ = c.shutdown(Shutdown::Both);
    Ok(())
}

fn qget(q: &str, k: &str) -> String { q.split('&').find_map(|p| p.split_once('=').filter(|(a, _)| *a == k).map(|(_, b)| b.to_string())).unwrap_or_default() }
fn ctype(n: &str) -> &'static str {
    match n.rsplit('.').next().unwrap_or("") { "html" => "text/html; charset=utf-8", "js" => "text/javascript; charset=utf-8", "css" => "text/css; charset=utf-8",
        "woff2" => "font/woff2", "woff" => "font/woff", "ttf" => "font/ttf", "png" => "image/png", "svg" => "image/svg+xml", "ico" => "image/x-icon", "json" => "application/json", _ => "application/octet-stream" }
}

/// همهٔ درخواست‌ها (هم از شبکه، هم از خود برنامهٔ سرور با IPC)
pub fn route(r: &Req) -> Res {
    let p = r.path.as_str();
    if r.method == "GET" && !p.starts_with("/lan/") && !p.starts_with("/v1/") {
        let dir = st().dir.clone();
        let n = if p == "/" || p == "/index.html" || p == "/app/" || p == "/app" { "index.html".to_string() } else { p.trim_start_matches("/app/").trim_start_matches('/').to_string() };
        return match safe_app_path(&dir, &n).and_then(|f| std::fs::read(f).ok()) {
            Some(mut b) => {
                if n == "index.html" {
                    let s = String::from_utf8_lossy(&b).to_string();
                    let i = s.find("<head").and_then(|i| s[i..].find('>').map(|j| i + j + 1)).unwrap_or(0);
                    b = format!("{}<script>window.__RS_LAN=1;window.__RS_WEB=1</script>{}", &s[..i], &s[i..]).into_bytes();
                }
                Res { code: 200, ctype: ctype(&n), body: b }
            }
            None if n == "index.html" => Res { code: 200, ctype: "text/html; charset=utf-8", body: "<!doctype html><meta charset=utf-8><body dir=rtl style='font-family:Tahoma;padding:40px'><h2>تضمین تراز — سرور شبکه</h2><p>برنامه هنوز روی کامپیوتر سرور آماده نشده. یک بار برنامهٔ ویندوز را روی کامپیوتر سرور با اینترنت باز کن.</p>".as_bytes().to_vec() },
            None => txt(404, "not found".into()),
        };
    }
    if p.starts_with("/v1/") { return Res { code: 503, ctype: "application/json; charset=utf-8", body: r#"{"ok":false,"msg":"در حالت شبکهٔ محلی این امکان در دسترس نیست (به اینترنت نیاز دارد)."}"#.as_bytes().to_vec() }; }
    if p == "/lan/ping" { return txt(200, format!("tazmin-lan\t1\t{}", std::env::var("COMPUTERNAME").unwrap_or_default())); }
    if p == "/lan/login" && r.method == "POST" { return login(r); }
    // بقیه: نیاز به ورود
    let me = { let s = st(); s.tokens.get(&r.token).copied() };
    let me = match me { Some(u) if !r.token.is_empty() => u, _ => return txt(401, "auth".into()) };
    let (admin, uname, perms) = if me == 0 { (true, "مدیر (کامپیوتر سرور)".to_string(), String::new()) } else {
        let s = st();
        match s.users.iter().find(|u| u.uid == me && u.active) { Some(u) => (u.admin, u.name.clone(), u.perms.clone()), None => return txt(401, "auth".into()) }
    };
    match (r.method.as_str(), p) {
        ("GET", "/lan/me") => txt(200, format!("{me}\t{uname}\t{}\t{perms}", if admin { 1 } else { 0 })),
        ("POST", "/lan/logout") => { let mut s = st(); s.tokens.remove(&r.token); save_tokens(&s); txt(200, "ok".into()) }
        ("GET", "/lan/pull") => {
            let since: u64 = qget(&r.query, "since").parse().unwrap_or(0);
            let s = st();
            let mut v: Vec<(&String, &Doc)> = s.docs.iter().filter(|(_, d)| d.rev > since && !(since == 0 && d.del)).collect();
            v.sort_by_key(|x| x.1.rev);
            let mut out = String::new(); let mut last = since; let mut more = false; let mut n = 0;
            for (k, d) in v {
                if n > 0 && (out.len() > 6_000_000 || n >= 3000) { more = true; break; }
                out.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", d.rev, d.by, if d.del { 1 } else { 0 }, k, if d.del { "" } else { &d.data }));
                last = d.rev; n += 1;
            }
            if !more && since == 0 { last = last.max(s.rev); }
            txt(200, format!("{}\t{}\t{}\t{}\n{}", s.rev, me, if more { 1 } else { 0 }, last, out))
        }
        ("POST", "/lan/push") => {
            let body = String::from_utf8_lossy(&r.body).to_string();
            let mut s = st();
            let mut log = String::new(); let mut rej = String::new(); let mut n = 0;
            for l in body.lines() {
                let p: Vec<&str> = l.splitn(3, '\t').collect();
                if p.len() < 3 || !ok_col(p[0]) || !ok_rid(p[1]) { continue; }
                let key = format!("{}\t{}", p[0], p[1]);
                if p[0] == "_" && p[1] == "users" && !admin {
                    let cur = s.docs.get(&key).filter(|d| !d.del).map(|d| d.data.clone()).unwrap_or_else(|| "-".into());
                    rej.push_str(&format!("rej\t{key}\t{cur}\n")); continue;
                }
                let del = p[2] == "-";
                s.rev += 1; let rev = s.rev;
                let data = if del { String::new() } else { p[2].to_string() };
                log.push_str(&format!("{rev}\t{me}\t{}\t{key}\t{data}\n", if del { 1 } else { 0 }));
                s.docs.insert(key, Doc { rev, by: me, del, data });
                n += 1;
            }
            if !log.is_empty() { append_log(&s, &log); }
            txt(200, format!("{}\t{}\n{}", s.rev, n, rej))
        }
        _ => txt(404, "not found".into()),
    }
}

fn login(r: &Req) -> Res {
    let b = String::from_utf8_lossy(&r.body).to_string();
    let mut it = b.splitn(2, '\n');
    let (user, pass) = (it.next().unwrap_or("").trim().to_lowercase(), it.next().unwrap_or("").trim_end_matches(['\r', '\n']).to_string());
    {
        let s = st();
        if let Some((n, t)) = s.fails.get(&r.ip) { if *n >= 6 && now() - *t < 300 { return txt(429, "err\tچند بار رمز اشتباه وارد شد؛ ۵ دقیقهٔ دیگر دوباره امتحان کن.".into()); } }
    }
    let u = { let s = st(); s.users.iter().find(|x| x.user == user).cloned() };
    let ok = match &u { Some(x) if x.active => pass_hash(&x.salt, &pass) == x.hash, _ => { let _ = pass_hash("x", &pass); false } };
    let mut s = st();
    if !ok {
        let e = s.fails.entry(r.ip.clone()).or_insert((0, now()));
        if now() - e.1 > 300 { *e = (0, now()); }
        e.0 += 1; e.1 = now();
        return txt(403, "err\tنام کاربری یا رمز درست نیست.".into());
    }
    s.fails.remove(&r.ip);
    let u = u.unwrap();
    let t = rand_hex(40);
    s.tokens.insert(t.clone(), u.uid);
    save_tokens(&s);
    txt(200, format!("ok\t{t}\t{}\t{}\t{}\t{}", u.uid, u.name, if u.admin { 1 } else { 0 }, u.perms))
}


// ---------------- صفحه‌های برنامهٔ ویندوز از داخل خود برنامه (فقط روی همین کامپیوتر: 127.0.0.1) ----------------
pub const UI_PORT: u16 = 8786;
static UI: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
static UI_RUN: AtomicBool = AtomicBool::new(false);
const MIG_HTML: &str = r#"<!doctype html><meta charset=utf-8><body dir=rtl style="font-family:Tahoma;padding:40px;background:#f3f6f8">در حال انتقال اطلاعات…
<script>(async()=>{const inv=(c,a)=>window.__TAURI_INTERNALS__.invoke(c,a);try{const o=JSON.parse(await inv('mig_get')||'{}');let real=false;
try{const S=JSON.parse(localStorage.getItem('faktor-saz-v1')||'null');real=!!(S&&!S.demo&&((S.invoices||[]).length||(S.parties||[]).length))}catch(e){}
if(!real&&Object.keys(o).length){for(const k in o){try{localStorage.setItem(k,o[k])}catch(e){}}}await inv('mig_done')}catch(e){}
location.replace('/?desktop=1')})()</script>"#;
pub fn ui_dirs() -> Option<&'static (PathBuf, PathBuf)> { UI.get() }
pub fn ui_start(bundle: PathBuf, hot: PathBuf) -> Result<(), String> {
    let _ = UI.set((bundle, hot));
    if UI_RUN.load(Ordering::SeqCst) { return Ok(()); }
    let l = TcpListener::bind(("127.0.0.1", UI_PORT)).map_err(|e| format!("پورت {UI_PORT} باز نشد: {e}"))?;
    UI_RUN.store(true, Ordering::SeqCst);
    std::thread::spawn(move || { for c in l.incoming() { if let Ok(c) = c { std::thread::spawn(move || { let _ = serve_with(c, ui_route); }); } } });
    Ok(())
}
pub fn ui_running() -> bool { UI_RUN.load(Ordering::SeqCst) }
fn ok_rel(n: &str) -> bool { !n.is_empty() && n.len() <= 120 && !n.contains("..") && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b)) && !n.starts_with('/') }
fn ui_route(r: &Req) -> Res {
    if r.method != "GET" { return txt(404, "not found".into()); }
    if r.path == "/__mig.html" { return Res { code: 200, ctype: "text/html; charset=utf-8", body: MIG_HTML.as_bytes().to_vec() }; }
    let n = if r.path == "/" || r.path == "/index.html" { "index.html".to_string() } else { r.path.trim_start_matches('/').to_string() };
    if !ok_rel(&n) { return txt(404, "not found".into()); }
    let (b, h) = match UI.get() { Some(x) => x, None => return txt(404, "not found".into()) };
    let hot_ok = h.join("manifest.json").exists();
    let f = if hot_ok && h.join(&n).is_file() { h.join(&n) } else { b.join(&n) };
    match std::fs::read(&f) { Ok(body) => Res { code: 200, ctype: ctype(&n), body }, Err(_) => txt(404, "not found".into()) }
}
pub fn ui_status() -> String {
    match UI.get() {
        Some((b, h)) => std::fs::read_to_string(h.join("manifest.json")).or_else(|_| std::fs::read_to_string(b.join("manifest.json"))).unwrap_or_else(|_| "{}".into()),
        None => "{}".into(),
    }
}
pub fn ui_put(name: &str, data: &[u8]) -> Result<(), String> {
    let (_, h) = UI.get().ok_or("no ui")?;
    if !ok_rel(name) { return Err("bad name".into()); }
    let p = h.join(".staging").join(name);
    if let Some(d) = p.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    std::fs::write(p, data).map_err(|e| e.to_string())
}
fn move_tree(from: &PathBuf, to: &PathBuf) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?; let p = e.path(); let t = to.join(e.file_name());
        if p.is_dir() { move_tree(&p, &t)?; } else { let _ = std::fs::remove_file(&t); std::fs::rename(&p, &t).or_else(|_| std::fs::copy(&p, &t).map(|_| ()))?; }
    }
    Ok(())
}
pub fn ui_commit(manifest: &str) -> Result<(), String> {
    let (_, h) = UI.get().ok_or("no ui")?;
    let st = h.join(".staging");
    if st.is_dir() { move_tree(&st, h).map_err(|e| e.to_string())?; let _ = std::fs::remove_dir_all(&st); }
    std::fs::write(h.join("manifest.json"), manifest).map_err(|e| e.to_string())
}
pub fn ui_reset() { if let Some((_, h)) = UI.get() { let _ = std::fs::remove_dir_all(h); } }
