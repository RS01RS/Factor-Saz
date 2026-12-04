//! برنامهٔ مدیریت تضمین تراز برای ویندوز: پنجره‌ای امن که فقط پنل مدیریت سرور را باز می‌کند.
//! هیچ فرمانی به صفحهٔ پنل داده نمی‌شود (پنل نمی‌تواند به فایل‌ها یا سیستم دست بزند).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Tazmin Admin");
}
