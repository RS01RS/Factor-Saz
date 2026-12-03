// همهٔ فرمان‌های برنامه باید در فهرست مجوزها باشند؛ صفحهٔ برنامه از 127.0.0.1:8786 اجرا می‌شود و بدون مجوز صریح
// تائوری اجازهٔ صدا زدنشان را نمی‌دهد («not allowed by ACL»).
fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&[
        "hw_tcp",
        "hw_serial_list",
        "hw_serial",
        "fs_save",
        "fs_reveal",
        "open_url",
        "lan_start",
        "lan_stop",
        "lan_status",
        "lan_users",
        "lan_users_get",
        "lan_sessions",
        "lan_kick",
        "lan_audit",
        "lan_settings_get",
        "lan_settings_set",
        "lan_backup_now",
        "lan_key_get",
        "lan_key_set",
        "lan_dir_path",
        "lan_cache",
        "lan_req",
        "lan_client_set",
        "lan_client_get",
        "ui_info",
        "ui_status",
        "ui_put",
        "ui_commit",
        "ui_reset",
        "mig_put",
        "mig_get",
        "mig_done",
    ])))
    .expect("failed to run tauri-build");
}
