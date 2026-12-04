// تضمین تراز — نسخهٔ ویندوز: پنجرهٔ برنامه که نسخهٔ وب سرور را باز می‌کند
// + پل سخت‌افزار برای صندوق: کارتخوان شبکه‌ای (TCP)، درگاه سریال/USB (کارتخوان، ترازو، چاپگر)، چاپگر شبکه
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

mod lan;
mod json;
mod seal;
mod store;
mod storetypes;

fn read_all(r: &mut dyn Read, total_ms: u64, idle_ms: u64) -> Vec<u8> {
    let start = Instant::now();
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let mut last = Instant::now();
    loop {
        if start.elapsed() > Duration::from_millis(total_ms) { break; }
        match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => { out.extend_from_slice(&buf[..n]); last = Instant::now(); }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {
                if !out.is_empty() && last.elapsed() > Duration::from_millis(idle_ms) { break; }
            }
            Err(_) => break,
        }
    }
    out
}

/// فرستادن داده به دستگاه شبکه‌ای و خواندن پاسخ (کارتخوان، چاپگر ۹۱۰۰)
#[tauri::command]
async fn hw_tcp(host: String, port: u16, data: String, timeout_ms: u64, expect_reply: bool) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = B64.decode(data.as_bytes()).map_err(|e| e.to_string())?;
        let addr = (host.as_str(), port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("address")?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(5000)).map_err(|e| format!("connect: {e}"))?;
        s.set_read_timeout(Some(Duration::from_millis(300))).ok();
        s.write_all(&bytes).map_err(|e| format!("write: {e}"))?;
        s.flush().ok();
        if !expect_reply { return Ok(String::new()); }
        let out = read_all(&mut s, timeout_ms.max(1000), 800);
        Ok(B64.encode(out))
    }).await.map_err(|e| e.to_string())?
}

/// فهرست درگاه‌های سریال/USB
#[tauri::command]
fn hw_serial_list() -> Vec<String> {
    serialport::available_ports().map(|v| v.into_iter().map(|p| p.port_name).collect()).unwrap_or_default()
}

/// نوشتن روی درگاه سریال و خواندن پاسخ (کارتخوان سریال، ترازو، چاپگر)
#[tauri::command]
async fn hw_serial(port: String, baud: u32, data: String, read_ms: u64) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = B64.decode(data.as_bytes()).map_err(|e| e.to_string())?;
        let mut p = serialport::new(&port, if baud == 0 { 9600 } else { baud }).timeout(Duration::from_millis(200)).open().map_err(|e| format!("open: {e}"))?;
        if !bytes.is_empty() { p.write_all(&bytes).map_err(|e| format!("write: {e}"))?; p.flush().ok(); }
        if read_ms == 0 { return Ok(String::new()); }
        let out = read_all(&mut p, read_ms, 400);
        Ok(B64.encode(out))
    }).await.map_err(|e| e.to_string())?
}

/// پوشهٔ «اسناد\تضمین تراز» (مثل Download/تضمین تراز در اندروید)
fn base_dir() -> std::path::PathBuf {
    let home = std::env::var("USERPROFILE").map(std::path::PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
    let docs = home.join("Documents");
    (if docs.is_dir() { docs } else { home }).join("تضمین تراز")
}
fn clean(p: &str) -> String {
    p.chars().map(|c| if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 { '-' } else { c }).collect::<String>().trim().trim_matches('.').chars().take(120).collect()
}

/// ذخیرهٔ فایل در «اسناد\تضمین تراز\پوشه»؛ keep>0 یعنی فقط همین تعداد فایل آخر پوشه بماند (پشتیبان خودکار)
#[tauri::command]
fn fs_save(folder: String, name: String, data: String, keep: u32) -> Result<String, String> {
    let bytes = B64.decode(data.as_bytes()).map_err(|e| e.to_string())?;
    let mut dir = base_dir();
    for part in folder.split(['/', '\\']) { let c = clean(part); if !c.is_empty() { dir = dir.join(c); } }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut n = clean(&name); if n.is_empty() { n = "file".into(); }
    let mut path = dir.join(&n);
    if keep == 0 && path.exists() {
        let (stem, ext) = match n.rfind('.') { Some(i) => (n[..i].to_string(), n[i..].to_string()), None => (n.clone(), String::new()) };
        let mut k = 2; while path.exists() && k < 1000 { path = dir.join(format!("{stem} ({k}){ext}")); k += 1; }
    }
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    if keep > 0 {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            let mut v: Vec<(std::time::SystemTime, std::path::PathBuf)> = rd.filter_map(|e| e.ok()).filter(|e| e.path().is_file())
                .filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()).map(|t| (t, e.path()))).collect();
            v.sort_by(|a, b| b.0.cmp(&a.0));
            for (_, p) in v.into_iter().skip(keep as usize) { let _ = std::fs::remove_file(p); }
        }
    }
    Ok(path.to_string_lossy().into_owned())
}

/// نشان دادن فایل یا پوشه در File Explorer (فقط داخل پوشهٔ تضمین تراز)
#[tauri::command]
fn fs_reveal(path: String) -> Result<(), String> {
    let base = base_dir();
    let p = if path.is_empty() { base.clone() } else { std::path::PathBuf::from(&path) };
    if !p.starts_with(&base) || path.contains("..") { return Err("bad path".into()); }
    let _ = std::fs::create_dir_all(&base);
    let mut c = std::process::Command::new("explorer.exe");
    if p.is_file() { c.arg(format!("/select,{}", p.display())); } else { c.arg(&p); }
    c.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// باز کردن لینک در مرورگر یا برنامهٔ پیش‌فرض ویندوز (واتساپ، تلگرام، ایمیل، …)
#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    let ok = ["https://", "http://", "mailto:", "tel:", "whatsapp:", "tg:", "sms:"].iter().any(|p| url.starts_with(p));
    if !ok || url.len() > 8000 || url.chars().any(|c| c == '"' || (c as u32) < 32) { return Err("bad url".into()); }
    std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", &url]).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ---------------- شبکهٔ محلی ----------------
fn lan_dir() -> std::path::PathBuf { base_dir().join("شبکه") }
fn lan_key() -> std::path::PathBuf { app_data().join("lan.key") }
fn lan_init() -> Result<(), String> { lan::init(lan_dir(), lan_key()) }

#[tauri::command]
async fn lan_start() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| { lan::start(lan_dir(), lan_key())?; Ok(lan::status()) }).await.map_err(|e| e.to_string())?
}
#[tauri::command]
fn lan_stop() -> String { lan::stop(lan_dir()); lan::status() }
#[tauri::command]
fn lan_status() -> String { match lan_init() { Ok(_) => lan::status(), Err(e) => format!("err\t{e}") } }
#[tauri::command]
fn lan_users(text: String) -> Result<usize, String> { lan_init()?; lan::set_users(&text) }
#[tauri::command]
fn lan_users_get() -> Result<String, String> { lan_init()?; Ok(lan::users_text()) }
#[tauri::command]
fn lan_sessions() -> Result<String, String> { lan_init()?; Ok(lan::sessions()) }
#[tauri::command]
fn lan_kick(uid: u32, tok: String) -> Result<(), String> { lan_init()?; lan::kick(uid, &tok); Ok(()) }
#[tauri::command]
fn lan_audit(uid: i64, from: u64, to: u64) -> Result<String, String> { lan_init()?; Ok(lan::audit_text(uid, from, to)) }
#[tauri::command]
fn lan_settings_get() -> Result<String, String> { lan_init()?; Ok(lan::settings()) }
#[tauri::command]
async fn lan_settings_set(port: u16, name: String, keep: u32, bkdir: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        lan_init()?; let old = lan::port(); lan::set_settings(port, &name, keep, &bkdir)?;
        if old != port && lan::enabled(&lan_dir()) { lan::restart(lan_dir(), lan_key())?; }
        Ok(lan::status())
    }).await.map_err(|e| e.to_string())?
}
#[tauri::command]
async fn lan_backup_now() -> Result<String, String> { tauri::async_runtime::spawn_blocking(|| { lan_init()?; lan::backup_now() }).await.map_err(|e| e.to_string())? }
#[tauri::command]
fn lan_key_get() -> Result<String, String> { lan_init()?; Ok(lan::recovery_key()) }
#[tauri::command]
fn lan_key_set(key: String) -> Result<(), String> {
    let h = key.trim().to_lowercase().replace([' ', '-'], "");
    if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("کلید ۶۴ نویسه است".into()); }
    std::fs::create_dir_all(app_data()).map_err(|e| e.to_string())?; std::fs::write(lan_key(), h).map_err(|e| e.to_string())?; lan_init()
}
#[tauri::command]
async fn lan_key_new() -> Result<String, String> { tauri::async_runtime::spawn_blocking(|| { lan_init()?; lan::rotate_key() }).await.map_err(|e| e.to_string())? }
/// به‌روزرسانی: خود برنامه فایل نصب را می‌گیرد (نه مرورگر)، اثر SHA-256 را با سرور می‌سنجد و اجرا می‌کند.
/// فایلی که برنامه دانلود می‌کند «نشان اینترنت» ندارد، پس هشدار SmartScreen برای به‌روزرسانی‌ها نمی‌آید.
#[tauri::command]
async fn win_update(app: tauri::AppHandle, url: String, sha: String) -> Result<(), String> {
    let sha = sha.trim().to_lowercase();
    if !url.starts_with("https://") || url.len() > 500 || url.chars().any(|c| c == '\'' || c == '"' || c == '`' || c == '$' || (c as u32) < 33) { return Err("bad url".into()); }
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) { return Err("bad sha".into()); }
    // فقط از سرورهای خود تضمین تراز (نه هر آدرسی)
    let host = url.trim_start_matches("https://").split(['/', '?', ':']).next().unwrap_or("").to_lowercase();
    let ok = ["tazmintaraz.ir", "tazminhesabdari.ir", "taraztazmin.ir"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")));
    if !ok { return Err("فقط از سرور تضمین تراز".into()); }
    let f = tauri::async_runtime::spawn_blocking(move || -> Result<std::path::PathBuf, String> {
        let dir = std::env::temp_dir().join("TazminTarazUpdate");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let f = dir.join("Tazmin-Taraz-Setup.exe");
        let _ = std::fs::remove_file(&f);
        let out = f.to_string_lossy().replace('\'', "''");
        let ps = format!("$ProgressPreference='SilentlyContinue';[Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12;Invoke-WebRequest -UseBasicParsing -Uri '{url}' -OutFile '{out}'");
        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &ps]);
        #[cfg(windows)] { use std::os::windows::process::CommandExt; cmd.creation_flags(0x0800_0000); }
        let st = cmd.status().map_err(|e| e.to_string())?;
        if !st.success() { return Err("دانلود نشد".into()); }
        let b = std::fs::read(&f).map_err(|e| e.to_string())?;
        let got: String = lan::sha256(&b).iter().map(|x| format!("{:02x}", x)).collect();
        if b.len() < 2 || &b[..2] != b"MZ" || got != sha { let _ = std::fs::remove_file(&f); return Err("فایل دانلودشده سالم نیست".into()); }
        Ok(f)
    }).await.map_err(|e| e.to_string())??;
    std::process::Command::new(&f).spawn().map_err(|e| e.to_string())?;
    let h = app.clone();
    std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(1500)); h.exit(0); });
    Ok(())
}
#[tauri::command]
fn lan_dir_path() -> String { lan_dir().to_string_lossy().into_owned() }
#[tauri::command]
fn lan_cache(name: String, data: String) -> Result<(), String> {
    let _ = lan_init();
    let b = B64.decode(data.as_bytes()).map_err(|e| e.to_string())?;
    lan::cache_file(&name, &b)
}
/// درخواست خود کامپیوتر سرور به سرور شبکه (بدون رمز؛ به عنوان مدیر)
#[tauri::command]
async fn lan_req(method: String, path: String, body: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        lan_init()?;
        let token = lan::admin_token();
        let (p, q) = match path.split_once('?') { Some((a, b)) => (a.to_string(), b.to_string()), None => (path.clone(), String::new()) };
        if !p.starts_with("/lan/") { return Err("bad path".to_string()); }
        let r = lan::route(&lan::Req { method, path: p, query: q, token, body: body.into_bytes(), ip: "ipc".into(), agent: "سرور".into() });
        Ok(format!("{}\n{}", r.code, String::from_utf8_lossy(&r.body)))
    }).await.map_err(|e| e.to_string())?
}
/// این کامپیوتر به سرور شبکهٔ دیگری وصل شود (خالی = حالت اینترنتی)
#[tauri::command]
fn lan_client_set(addr: String) -> Result<(), String> {
    let d = lan_dir(); let _ = std::fs::create_dir_all(&d);
    if addr.is_empty() { let _ = std::fs::remove_file(d.join("client.txt")); return Ok(()); }
    if addr.len() > 70 || !addr.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':') { return Err("bad addr".into()); }
    std::fs::write(d.join("client.txt"), addr).map_err(|e| e.to_string())
}
#[tauri::command]
fn lan_client_get() -> String { std::fs::read_to_string(lan_dir().join("client.txt")).unwrap_or_default().trim().to_string() }

// ---------------- صفحه‌های داخل برنامه و انتقال اطلاعات نسخهٔ قبلی ----------------
fn app_data() -> std::path::PathBuf {
    let b = std::env::var("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(|_| base_dir());
    let d = b.join("TazminTaraz"); let _ = std::fs::create_dir_all(&d); d
}
fn bundle_dir() -> std::path::PathBuf {
    let exe = std::env::current_exe().ok().and_then(|p| p.parent().map(|x| x.to_path_buf())).unwrap_or_default();
    for c in [exe.join("ui"), exe.join("resources").join("ui"), exe.join("_up_").join("ui")] { if c.join("index.html").is_file() { return c; } }
    exe.join("ui")
}
#[tauri::command]
fn ui_info() -> String {
    let b = bundle_dir();
    format!("{}\t{}\t{}", if lan::ui_running() { 1 } else { 0 }, if app_data().join("migrated").exists() { 1 } else { 0 }, if b.join("index.html").is_file() || app_data().join("ui").join("manifest.json").exists() { 1 } else { 0 })
}
#[tauri::command]
fn ui_status() -> String { lan::ui_status() }
#[tauri::command]
fn ui_put(name: String, data: String) -> Result<(), String> { let b = B64.decode(data.as_bytes()).map_err(|e| e.to_string())?; lan::ui_put(&name, &b) }
#[tauri::command]
fn ui_commit(manifest: String) -> Result<(), String> { lan::ui_commit(&manifest) }
#[tauri::command]
fn ui_reset() { lan::ui_reset() }
#[tauri::command]
fn mig_put(data: String) -> Result<(), String> { std::fs::write(app_data().join("mig.json"), data).map_err(|e| e.to_string()) }
#[tauri::command]
fn mig_get() -> String { std::fs::read_to_string(app_data().join("mig.json")).unwrap_or_default() }
#[tauri::command]
fn mig_done() { let _ = std::fs::write(app_data().join("migrated"), "1"); }

fn main() {
    // اگر این کامپیوتر سرور شبکه است، سرور همراه برنامه بالا بیاید (حتی بدون اینترنت)
    { let d = lan_dir(); if lan::enabled(&d) { let _ = lan::start(d, lan_key()); } }
    let _ = lan::ui_start(bundle_dir(), app_data().join("ui"));
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![hw_tcp, hw_serial_list, hw_serial, fs_save, fs_reveal, open_url,
            lan_start, lan_stop, lan_status, lan_users, lan_users_get, lan_sessions, lan_kick, lan_audit, lan_settings_get, lan_settings_set, lan_backup_now, lan_key_get, lan_key_set, lan_key_new, win_update, lan_dir_path, lan_cache, lan_req, lan_client_set, lan_client_get,
            ui_info, ui_status, ui_put, ui_commit, ui_reset, mig_put, mig_get, mig_done])
        .run(tauri::generate_context!())
        .expect("error while running Tazmin Taraz");
}
