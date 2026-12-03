//! نوع‌های مشترک دیتابیس سرور شبکه
#[derive(Clone, Debug, Default)]
pub struct Doc { pub rev: u64, pub by: u32, pub owner: u32, pub del: bool, pub data: String }
#[derive(Clone, Debug)]
pub struct Put { pub col: String, pub rid: String, pub by: u32, pub owner: u32, pub del: bool, pub data: String }
#[derive(Clone, Debug, Default)]
pub struct User { pub uid: u32, pub user: String, pub name: String, pub salt: String, pub hash: String, pub admin: bool, pub active: bool, pub own_only: bool, pub perms: String }
#[derive(Clone, Debug, Default)]
pub struct Sess { pub tok: String, pub uid: u32, pub ip: String, pub agent: String, pub created: u64, pub seen: u64 }
#[derive(Clone, Debug, Default)]
pub struct Audit { pub id: u64, pub at: u64, pub uid: u32, pub act: String, pub col: String, pub rid: String, pub info: String }
/// اسنادی که کاربر «فقط کارهای خودش» از دیگران نمی‌بیند
pub const PRIVATE: &[&str] = &["invoices", "orders", "vouchers", "cheques", "expenses", "loans", "shifts", "banktx", "transfers", "contracts", "tickets"];
