//! تضمین تراز — سرور شبکهٔ محلی (LAN)
//! یک کامپیوتر «سرور» می‌شود؛ بقیه (ویندوز، اندروید با وای‌فای، مرورگر) با نام کاربری و رمز وارد می‌شوند.
//! اطلاعات در دیتابیس SQLite رمزنگاری‌شده («اسناد\تضمین تراز\شبکه») نگه داشته می‌شود؛ کلید جدا در AppData.
//! مدیریت (کاربران، آنلاین‌ها، گزارش کار، تنظیمات، پشتیبان) فقط روی خود کامپیوتر سرور (IPC) است، نه کلاینت‌ها.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use crate::store;
use crate::store::{Put, User};
use crate::json;

pub const PORT: u16 = 8787;
const ITER: usize = 3000;

struct St { dir: PathBuf, keyf: PathBuf, fails: std::collections::HashMap<String, (u32, u64)> }
static ST: OnceLock<Mutex<St>> = OnceLock::new();
static RUN: AtomicBool = AtomicBool::new(false);
static CUR_PORT: AtomicU16 = AtomicU16::new(PORT);

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
fn st() -> std::sync::MutexGuard<'static, St> {
    let m = ST.get_or_init(|| Mutex::new(St { dir: PathBuf::new(), keyf: PathBuf::new(), fails: Default::default() }));
    match m.lock() { Ok(g) => g, Err(p) => p.into_inner() }
}

// ---------------- SHA-256 ----------------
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


// ---------------- باز کردن دیتابیس ----------------
fn ok_col(c: &str) -> bool { !c.is_empty() && c.len() <= 40 && c.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') }
fn ok_rid(r: &str) -> bool { !r.is_empty() && r.len() <= 80 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)) }
fn clean_txt(s: &str, n: usize) -> String { s.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).take(n).collect::<String>().trim().to_string() }
fn rand_bytes32() -> [u8; 32] { let h = rand_hex(64); let mut k = [0u8; 32]; for i in 0..32 { k[i] = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap_or(0); } k }

/// dir = پوشهٔ دیتابیس (اسناد\تضمین تراز\شبکه)، keyf = فایل کلید (AppData)
pub fn init(dir: PathBuf, keyf: PathBuf) -> Result<(), String> {
    if store::is_open() { return Ok(()); }
    let _ = std::fs::create_dir_all(dir.join("app"));
    if let Some(p) = keyf.parent() { let _ = std::fs::create_dir_all(p); }
    { let mut s = st(); s.dir = dir.clone(); s.keyf = keyf.clone(); }
    let key = match std::fs::read_to_string(&keyf).ok().and_then(|t| { let t = t.trim().to_string(); if t.len() == 64 { Some(t) } else { None } }) {
        Some(h) => { let mut k = [0u8; 32]; for i in 0..32 { k[i] = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).map_err(|e| e.to_string())?; } k }
        None => {
            if dir.join("tazmin-lan.db").exists() { return Err("کلید دیتابیس روی این کامپیوتر نیست. «بازیابی با کلید» را بزن.".into()); }
            let k = rand_bytes32(); std::fs::write(&keyf, hex(&k)).map_err(|e| e.to_string())?; k
        }
    };
    // اگر وسط «ساخت کلید تازه» برنامه بسته شده بود: کلیدی را بردار که اسناد را باز می‌کند
    let dbp = dir.join("tazmin-lan.db");
    let mut key = key;
    let tmp = keyf.with_extension("new");
    if let Some(nk) = std::fs::read_to_string(&tmp).ok().and_then(|t| parse_key(t.trim())) {
        store::open(&dbp, key)?;
        if !store::key_ok(&key) && store::key_ok(&nk) { key = nk; let _ = std::fs::rename(&tmp, &keyf); } else { let _ = std::fs::remove_file(&tmp); }
    }
    store::open(&dbp, key)?;
    migrate_old(&dir);
    Ok(())
}
fn parse_key(h: &str) -> Option<[u8; 32]> {
    if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let mut k = [0u8; 32]; for i in 0..32 { k[i] = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()?; } Some(k)
}
/// کلید تازهٔ دیتابیس: اول پشتیبان با کلید فعلی، بعد همهٔ اسناد با کلید تازه
pub fn rotate_key() -> Result<String, String> {
    let _ = backup_now();
    let newk = rand_bytes32(); let h = hex(&newk);
    let kf = st().keyf.clone(); let tmp = kf.with_extension("new");
    std::fs::write(&tmp, &h).map_err(|e| e.to_string())?;
    let n = match store::rekey(newk) { Ok(n) => n, Err(e) => { let _ = std::fs::remove_file(&tmp); return Err(e); } };
    std::fs::rename(&tmp, &kf).map_err(|e| e.to_string())?;
    store::audit(0, "key_rotate", "", "", &format!("کلید تازه ({n} سند)"));
    Ok(h)
}
/// کلید بازیابی (برای انتقال سرور به کامپیوتر دیگر)
pub fn recovery_key() -> String { std::fs::read_to_string(&st().keyf).unwrap_or_default().trim().to_string() }
pub fn set_recovery_key(h: &str) -> Result<(), String> {
    let h = h.trim().to_lowercase().replace([' ', '-'], "");
    if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("کلید ۶۴ نویسه است".into()); }
    let kf = st().keyf.clone(); std::fs::write(kf, h).map_err(|e| e.to_string())
}
/// انتقال از نسخهٔ قبلی سرور شبکه (فایل متنی) به دیتابیس
fn migrate_old(dir: &PathBuf) {
    if let Ok(t) = std::fs::read_to_string(dir.join("docs.log")) {
        let mut items = vec![];
        let mut last: std::collections::HashMap<(String, String), (u64, Put)> = Default::default();
        for l in t.lines() {
            let p: Vec<&str> = l.splitn(6, '\t').collect(); if p.len() < 6 { continue; }
            let rev: u64 = p[0].parse().unwrap_or(0); let by: u32 = p[1].parse().unwrap_or(0);
            last.insert((p[3].into(), p[4].into()), (rev, Put { col: p[3].into(), rid: p[4].into(), by, owner: by, del: p[2] == "1", data: p[5].into() }));
        }
        let mut v: Vec<(u64, Put)> = last.into_values().collect(); v.sort_by_key(|x| x.0);
        for (_, p) in v { if !p.del { items.push(p); } }
        if store::put_many(&items).is_ok() { let _ = std::fs::rename(dir.join("docs.log"), dir.join("docs.log.old")); }
    }
    if store::users().is_empty() {
        if let Ok(t) = std::fs::read_to_string(dir.join("users.txt")) {
            let u: Vec<User> = t.lines().filter_map(|l| { let p: Vec<&str> = l.split('\t').collect(); if p.len() < 8 { return None; }
                Some(User { uid: p[0].parse().ok()?, user: clean_txt(p[1], 40).to_lowercase(), name: clean_txt(p[2], 80), salt: p[3].into(), hash: p[4].into(), admin: p[5] == "1", active: p[6] != "0", own_only: p.get(8) == Some(&"1"), perms: p[7].into() }) }).filter(|x| x.uid > 0).collect();
            if !u.is_empty() && store::set_users(&u).is_ok() { let _ = std::fs::rename(dir.join("users.txt"), dir.join("users.txt.old")); }
        }
    }
    let _ = std::fs::remove_file(dir.join("tokens.txt"));
}

// ---------------- مدیریت (فقط از خود برنامهٔ سرور) ----------------
/// فهرست کاربران: هر خط uid\tuser\tname\tsalt\thash\tadmin\tactive\tpermsB64\town_only
pub fn set_users(text: &str) -> Result<usize, String> {
    let mut u: Vec<User> = vec![]; let mut seen = std::collections::HashSet::new();
    for l in text.lines() {
        let p: Vec<&str> = l.split('\t').collect(); if p.len() < 8 { continue; }
        let uid: u32 = p[0].parse().map_err(|_| "uid")?; if uid == 0 { continue; }
        let x = User { uid, user: clean_txt(p[1], 40).to_lowercase(), name: clean_txt(p[2], 80), salt: p[3].into(), hash: p[4].into(), admin: p[5] == "1", active: p[6] != "0", perms: p[7].into(), own_only: p.get(8) == Some(&"1") };
        if x.user.is_empty() || !seen.insert(x.user.clone()) { return Err(format!("نام کاربری تکراری یا خالی: {}", x.user)); }
        u.push(x);
    }
    let old = store::users();
    store::set_users(&u)?;
    for x in &u { if let Some(o) = old.iter().find(|o| o.uid == x.uid) { if o.hash != x.hash || o.perms != x.perms || o.admin != x.admin || o.own_only != x.own_only { store::sess_del_uid(x.uid); } } }
    store::audit(0, "users", "", "", &format!("{} کاربر", u.len()));
    Ok(u.len())
}
pub fn users_text() -> String {
    store::users().iter().map(|x| format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", x.uid, x.user, x.name, x.salt, x.hash, x.admin as u8, x.active as u8, x.perms, x.own_only as u8)).collect::<Vec<_>>().join("\n")
}
pub fn admin_token() -> String {
    if let Some(t) = store::meta("admin_tok") { if store::sess_get(&t) == Some(0) { return t; } }
    let t = rand_hex(40); store::sess_add(&t, 0, "ipc", "سرور"); store::meta_set("admin_tok", &t); t
}
/// کاربران وصل: uid\tname\tip\tagent\tseen\ttokPrefix (فقط ۳۰ روز اخیر)
pub fn sessions() -> String {
    let u = store::users(); let n = now();
    store::sess_list().into_iter().filter(|s| n.saturating_sub(s.seen) < 30 * 86400).map(|s| format!("{}\t{}\t{}\t{}\t{}\t{}", s.uid, u.iter().find(|x| x.uid == s.uid).map(|x| x.name.clone()).unwrap_or_default(), s.ip, clean_txt(&s.agent, 120), s.seen, &s.tok[..8.min(s.tok.len())])).collect::<Vec<_>>().join("\n")
}
/// بیرون کردن: یک نشست (پیشوند توکن) یا همهٔ نشست‌های یک کاربر
pub fn kick(uid: u32, tokp: &str) {
    if tokp.len() >= 8 { for s in store::sess_list() { if s.tok.starts_with(tokp) && s.uid != 0 { store::sess_del(&s.tok); } } } else if uid > 0 { store::sess_del_uid(uid); }
    store::audit(0, "kick", "", "", &format!("{uid}"));
}
/// گزارش کار: id\tat\tuid\tact\tcol\trid\tinfo
pub fn audit_text(uid: i64, from: u64, to: u64) -> String {
    store::audit_list(uid, from, if to == 0 { u64::MAX / 2 } else { to }, 2000).into_iter().map(|a| format!("{}\t{}\t{}\t{}\t{}\t{}\t{}", a.id, a.at, a.uid, a.act, a.col, a.rid, clean_txt(&a.info, 200))).collect::<Vec<_>>().join("\n")
}
/// تنظیمات سرور: port, name, bk_keep, bk_dir
pub fn settings() -> String {
    format!("{}\t{}\t{}\t{}\t{}", store::meta("port").unwrap_or_else(|| PORT.to_string()), store::meta("name").unwrap_or_default(), store::meta("bk_keep").unwrap_or_else(|| "14".into()), store::meta("bk_dir").unwrap_or_default(), store::meta("bk_last").unwrap_or_default())
}
pub fn set_settings(port: u16, name: &str, keep: u32, bkdir: &str) -> Result<(), String> {
    if port < 1024 || port == crate::lan::UI_PORT { return Err("پورت باید بین ۱۰۲۴ و ۶۵۵۳۵ باشد (به‌جز ۸۷۸۶)".into()); }
    store::meta_set("port", &port.to_string()); store::meta_set("name", &clean_txt(name, 60)); store::meta_set("bk_keep", &keep.clamp(1, 365).to_string());
    store::meta_set("bk_dir", bkdir.trim()); store::audit(0, "settings", "", "", &format!("port {port}")); Ok(())
}
pub fn port() -> u16 { store::meta("port").and_then(|p| p.parse().ok()).unwrap_or(PORT) }
/// پشتیبان کامل دیتابیس (رمزنگاری‌شده) در پوشهٔ پشتیبان؛ فقط keep تای آخر می‌ماند
pub fn backup_now() -> Result<String, String> {
    let d = { let s = st(); match store::meta("bk_dir").filter(|x| !x.trim().is_empty()) { Some(x) => PathBuf::from(x), None => s.dir.join("پشتیبان") } };
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let t = now(); let f = d.join(format!("tazmin-lan-{}.db", t));
    store::backup(&f)?;
    store::meta_set("bk_last", &t.to_string());
    let keep: usize = store::meta("bk_keep").and_then(|x| x.parse().ok()).unwrap_or(14);
    if let Ok(rd) = std::fs::read_dir(&d) {
        let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("tazmin-lan-")).unwrap_or(false)).collect();
        v.sort(); let n = v.len(); for p in v.into_iter().take(n.saturating_sub(keep)) { let _ = std::fs::remove_file(p); }
    }
    store::audit(0, "backup", "", "", &f.to_string_lossy());
    Ok(f.to_string_lossy().into_owned())
}
fn backup_tick() {
    let last: u64 = store::meta("bk_last").and_then(|x| x.parse().ok()).unwrap_or(0);
    if now().saturating_sub(last) > 20 * 3600 { let _ = backup_now(); store::audit_prune(now().saturating_sub(400 * 86400)); }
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
/// وضعیت: روشن\tپورت\tآدرس‌ها\tتعداد اسناد\tکاربران\tبرنامه آماده\tآنلاین‌ها(۵ دقیقه)\tنام
pub fn status() -> String {
    let dir = st().dir.clone(); let n = now();
    let online = store::sess_list().iter().filter(|s| n.saturating_sub(s.seen) < 300).count();
    format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", if RUN.load(Ordering::SeqCst) { 1 } else { 0 }, CUR_PORT.load(Ordering::SeqCst), addrs().join(","), store::count(),
        store::users().len(), if dir.join("app").join("index.html").exists() { 1 } else { 0 }, online, store::meta("name").unwrap_or_default())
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
pub fn start(dir: PathBuf, keyf: PathBuf) -> Result<(), String> {
    init(dir.clone(), keyf)?;
    let _ = std::fs::write(dir.join("enabled"), "1");
    if RUN.load(Ordering::SeqCst) { return Ok(()); }
    let p = port();
    let l = TcpListener::bind(("0.0.0.0", p)).map_err(|e| format!("پورت {p} باز نشد: {e}"))?;
    CUR_PORT.store(p, Ordering::SeqCst);
    RUN.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        for c in l.incoming() {
            if !RUN.load(Ordering::SeqCst) { break; }
            if let Ok(c) = c { std::thread::spawn(move || { let _ = serve(c); }); }
        }
    });
    std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(60)); while RUN.load(Ordering::SeqCst) { backup_tick(); std::thread::sleep(Duration::from_secs(1800)); } });
    store::audit(0, "start", "", "", &format!("port {p}"));
    Ok(())
}
pub fn stop(dir: PathBuf) {
    let _ = std::fs::remove_file(dir.join("enabled"));
    if RUN.swap(false, Ordering::SeqCst) { let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], CUR_PORT.load(Ordering::SeqCst)).into(), Duration::from_millis(500)); store::audit(0, "stop", "", "", ""); }
}
pub fn restart(dir: PathBuf, keyf: PathBuf) -> Result<(), String> { stop(dir.clone()); std::thread::sleep(Duration::from_millis(400)); start(dir, keyf) }
pub fn enabled(dir: &PathBuf) -> bool { dir.join("enabled").exists() }

pub struct Req { pub method: String, pub path: String, pub query: String, pub token: String, pub body: Vec<u8>, pub ip: String, pub agent: String }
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
    let (mut clen, mut token, mut agent) = (0usize, String::new(), String::new());
    for l in lines {
        let (k, v) = match l.split_once(':') { Some(x) => x, None => continue };
        let k = k.trim().to_ascii_lowercase(); let v = v.trim();
        if k == "content-length" { clen = v.parse().unwrap_or(0); }
        if k == "authorization" { token = v.strip_prefix("Bearer ").unwrap_or("").to_string(); }
        if k == "user-agent" { agent = v.chars().take(160).collect(); }
    }
    if clen > 200 * 1024 * 1024 { return Ok(()); }
    let mut body = buf[he + 4..].to_vec();
    while body.len() < clen { let n = c.read(&mut tmp)?; if n == 0 { break; } body.extend_from_slice(&tmp[..n]); }
    body.truncate(clen);
    let (path, query) = match rl[1].split_once('?') { Some((a, b)) => (a.to_string(), b.to_string()), None => (rl[1].to_string(), String::new()) };
    let r = if rl[0] == "OPTIONS" { Res { code: 204, ctype: "text/plain", body: vec![] } } else { route(&Req { method: rl[0].to_string(), path, query, token, body, ip, agent }) };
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


// ---------------- دسترسی‌ها روی خود سرور (مثل سرور اینترنتی) ----------------
fn sec_of(col: &str, d: Option<&json::V>, old: Option<&json::V>) -> &'static str {
    if col == "invoices" {
        let t = d.and_then(|v| v.get("type")).or_else(|| old.and_then(|v| v.get("type"))).and_then(|v| v.str()).unwrap_or("");
        return if t == "service" { "services" } else { "invoices" };
    }
    match col { "products" | "orders" | "moves" | "counts" | "cats" | "transfers" => "catalog", "services" => "services", "parties" => "parties", "cheques" => "cheques", "loans" => "loans",
        "templates" | "tpls" | "shifts" | "tickets" => "invoices", "vouchers" | "accounts" | "sheets" => "acc", "expenses" | "assets" | "banks" | "banktx" => "expenses",
        "staff" | "payrolls" => "payroll", "contracts" => "contracts", _ => "settings" }
}
fn has(p: &json::V, sec: &str, act: &str) -> bool {
    let h = |s: &str| p.get(s).and_then(|a| a.arr()).map(|a| a.iter().any(|x| x.str() == Some(act))).unwrap_or(false);
    h(sec) || (sec == "services" && h("invoices"))
}

/// همهٔ درخواست‌های شبکه (و خود برنامهٔ سرور با IPC)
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
    if !store::is_open() { return txt(503, "db".into()); }
    if p == "/lan/ping" { return txt(200, format!("tazmin-lan\t2\t{}", store::meta("name").filter(|x| !x.is_empty()).unwrap_or_else(|| std::env::var("COMPUTERNAME").unwrap_or_default()))); }
    if p == "/lan/login" && r.method == "POST" { return login(r); }
    // بقیه: نیاز به ورود
    let me = match store::sess_get(&r.token) { Some(u) if !r.token.is_empty() => u, _ => return txt(401, "auth".into()) };
    let u = if me == 0 { User { uid: 0, name: "مدیر (کامپیوتر سرور)".into(), admin: true, active: true, ..Default::default() } } else {
        match store::users().into_iter().find(|u| u.uid == me && u.active) { Some(u) => u, None => { store::sess_del(&r.token); return txt(401, "auth".into()) } }
    };
    store::sess_seen(&r.token, &r.ip);
    let perms = if u.admin { json::V::Null } else { String::from_utf8(b64d(&u.perms).unwrap_or_default()).ok().and_then(|s| json::parse(&s)).unwrap_or(json::V::Obj(Default::default())) };
    match (r.method.as_str(), p) {
        ("GET", "/lan/me") => txt(200, format!("{me}\t{}\t{}\t{}\t{}", u.name, u.admin as u8, u.perms, u.own_only as u8)),
        // مجوز امضاشدهٔ پلنِ صاحب سرور: کلاینت‌ها همان امکانات پلن را دارند (امضا را خود برنامه بررسی می‌کند)
        ("GET", "/lan/lic") => txt(200, store::meta("lic").unwrap_or_default()),
        ("POST", "/lan/lic") => {
            if me != 0 { return txt(403, "admin".into()); }
            let t = String::from_utf8_lossy(&r.body).trim().to_string();
            if t.len() > 8000 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' || c == '=') { return txt(400, "bad".into()); }
            store::meta_set("lic", &t); txt(200, "ok".into())
        }
        ("POST", "/lan/logout") => { store::sess_del(&r.token); store::audit(me, "logout", "", "", &r.ip); txt(200, "ok".into()) }
        ("GET", "/lan/pull") => {
            let since: u64 = qget(&r.query, "since").parse().unwrap_or(0);
            let (v, more) = store::pull(since, 3000, 6_000_000, me, u.own_only && !u.admin);
            let head = store::head();
            let mut out = String::new(); let mut last = since;
            for (c, i, d) in &v { out.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\n", d.rev, d.by, d.del as u8, c, i, if d.del { "" } else { &d.data })); last = d.rev; }
            if !more { last = last.max(head); }
            if since == 0 { store::audit(me, "pull", "", "", &format!("{} سند", v.len())); }
            txt(200, format!("{}\t{}\t{}\t{}\n{}", head, me, more as u8, last, out))
        }
        ("POST", "/lan/push") => {
            let body = String::from_utf8_lossy(&r.body).to_string();
            let mut puts: Vec<Put> = vec![]; let mut rej = String::new();
            let lines: Vec<(String, String, String)> = body.lines().filter_map(|l| { let p: Vec<&str> = l.splitn(3, '\t').collect(); if p.len() < 3 || !ok_col(p[0]) || !ok_rid(p[1]) { None } else { Some((p[0].into(), p[1].into(), p[2].into())) } }).collect();
            let new_inv = !u.admin && lines.iter().any(|(c, i, d)| c == "invoices" && d != "-" && store::get(c, i).map(|x| x.del).unwrap_or(true));
            for (col, rid, data) in lines {
                let del = data == "-";
                let oldd = store::get(&col, &rid).filter(|x| !x.del);
                let mut ok = true;
                if col == "_" && rid == "users" && !u.admin { ok = false; }
                else if !u.admin {
                    let dv = if del { None } else { json::parse(&data) };
                    let ov = oldd.as_ref().and_then(|x| json::parse(&x.data));
                    // کاربر «فقط کارهای خودش» به سند خصوصی دیگران دست نمی‌زند
                    if u.own_only && crate::storetypes::PRIVATE.contains(&col.as_str()) && oldd.as_ref().map(|x| x.owner != me).unwrap_or(false) { ok = false; }
                    else {
                        let sec = if col == "_" { "settings" } else { sec_of(&col, dv.as_ref(), ov.as_ref()) };
                        let act = if del { "d" } else if oldd.is_none() { "a" } else { "e" };
                        ok = has(&perms, sec, act);
                        if !ok && act == "a" && new_inv && ["parties", "loans", "cheques"].contains(&col.as_str()) && (has(&perms, "invoices", "a") || has(&perms, "services", "a")) { ok = true; }
                        if !ok && col == "_" && rid == "settings" { if let (Some(d), Some(o)) = (&dv, &ov) { let k = ["numbers", "smsp", "updated"]; if d.without(&k) == o.without(&k) && (has(&perms, "invoices", "a") || has(&perms, "services", "a") || has(&perms, "smspanel", "e")) { ok = true; } } }
                        if !ok && act == "e" && col == "invoices" && has(&perms, "loans", "e") { if let (Some(d), Some(o)) = (&dv, &ov) { let k = ["payments", "updatedAt"]; if d.without(&k) == o.without(&k) { ok = true; } } }
                    }
                }
                if !ok { rej.push_str(&format!("rej\t{col}\t{rid}\t{}\n", oldd.map(|x| x.data).unwrap_or_else(|| "-".into()))); continue; }
                puts.push(Put { col, rid, by: me, owner: me, del, data: if del { String::new() } else { data } });
            }
            let rev = if puts.is_empty() { store::head() } else { match store::put_many(&puts) { Ok(v) => v, Err(e) => return txt(500, e) } };
            for p in puts.iter().filter(|p| p.col != "_" || p.rid != "settings").take(200) {
                let act = if p.del { "delete" } else { "save" };
                let info = if p.col == "invoices" && !p.del { json::parse(&p.data).map(|v| format!("{} {}", v.get("number").map(|n| match n { json::V::Str(s) => s.clone(), json::V::Num(s) => s.clone(), _ => String::new() }).unwrap_or_default(), v.get("customer").and_then(|c| c.get("name")).and_then(|x| x.str()).unwrap_or(""))).unwrap_or_default() } else { String::new() };
                store::audit(me, act, &p.col, &p.rid, &info);
            }
            if !rej.is_empty() { store::audit(me, "reject", "", "", &format!("{} مورد بدون اجازه", rej.lines().count())); }
            txt(200, format!("{}\t{}\n{}", rev, puts.len(), rej))
        }
        _ => txt(404, "not found".into()),
    }
}

fn login(r: &Req) -> Res {
    let b = String::from_utf8_lossy(&r.body).to_string();
    let mut it = b.splitn(2, '\n');
    let (user, pass) = (it.next().unwrap_or("").trim().to_lowercase(), it.next().unwrap_or("").trim_end_matches(['\r', '\n']).to_string());
    { let s = st(); if let Some((n, t)) = s.fails.get(&r.ip) { if *n >= 6 && now() - *t < 300 { return txt(429, "err\tچند بار رمز اشتباه وارد شد؛ ۵ دقیقهٔ دیگر دوباره امتحان کن.".into()); } } }
    let u = store::users().into_iter().find(|x| x.user == user);
    let ok = match &u { Some(x) if x.active => pass_hash(&x.salt, &pass) == x.hash, _ => { let _ = pass_hash("x", &pass); false } };
    if !ok {
        let mut s = st(); let e = s.fails.entry(r.ip.clone()).or_insert((0, now()));
        if now() - e.1 > 300 { *e = (0, now()); } e.0 += 1; e.1 = now(); drop(s);
        store::audit(u.as_ref().map(|x| x.uid).unwrap_or(0), "login_fail", "", "", &format!("{} {}", user, r.ip));
        return txt(403, "err\tنام کاربری یا رمز درست نیست.".into());
    }
    st().fails.remove(&r.ip);
    let u = u.unwrap();
    let t = rand_hex(40);
    store::sess_del_same(u.uid, &r.ip, &r.agent);
    store::sess_add(&t, u.uid, &r.ip, &r.agent);
    store::audit(u.uid, "login", "", "", &format!("{} {}", r.ip, clean_txt(&r.agent, 80)));
    txt(200, format!("ok\t{t}\t{}\t{}\t{}\t{}\t{}", u.uid, u.name, u.admin as u8, u.perms, u.own_only as u8))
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
