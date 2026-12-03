// تضمین تراز — نسخهٔ ویندوز: پنجرهٔ برنامه که نسخهٔ وب سرور را باز می‌کند
// + پل سخت‌افزار برای صندوق: کارتخوان شبکه‌ای (TCP)، درگاه سریال/USB (کارتخوان، ترازو، چاپگر)، چاپگر شبکه
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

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

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![hw_tcp, hw_serial_list, hw_serial, fs_save, fs_reveal, open_url])
        .run(tauri::generate_context!())
        .expect("error while running Tazmin Taraz");
}
