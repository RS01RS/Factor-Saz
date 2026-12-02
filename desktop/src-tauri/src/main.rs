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

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![hw_tcp, hw_serial_list, hw_serial])
        .run(tauri::generate_context!())
        .expect("error while running Tazmin Taraz");
}
