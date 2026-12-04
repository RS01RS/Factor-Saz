//! دیتابیس سرور شبکه: SQLite (داخل برنامه، بدون نصب) — اطلاعات اسناد رمزنگاری‌شده ذخیره می‌شود
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

pub use crate::storetypes::*;

static DB: OnceLock<Mutex<Option<(Connection, [u8; 32])>>> = OnceLock::new();
fn db() -> std::sync::MutexGuard<'static, Option<(Connection, [u8; 32])>> {
    let m = DB.get_or_init(|| Mutex::new(None));
    match m.lock() { Ok(g) => g, Err(p) => p.into_inner() }
}
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

pub fn open(path: &Path, key: [u8; 32]) -> Result<(), String> {
    let c = Connection::open(path).map_err(|e| e.to_string())?;
    c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA busy_timeout=5000;
      CREATE TABLE IF NOT EXISTS docs (col TEXT NOT NULL, rid TEXT NOT NULL, rev INTEGER NOT NULL, by_uid INTEGER NOT NULL, owner INTEGER NOT NULL, del INTEGER NOT NULL, data BLOB, PRIMARY KEY(col, rid));
      CREATE INDEX IF NOT EXISTS docs_rev ON docs(rev);
      CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS users (uid INTEGER PRIMARY KEY, user TEXT NOT NULL UNIQUE, name TEXT NOT NULL, salt TEXT NOT NULL, hash TEXT NOT NULL, admin INTEGER NOT NULL, active INTEGER NOT NULL, own_only INTEGER NOT NULL DEFAULT 0, perms TEXT NOT NULL);
      CREATE TABLE IF NOT EXISTS sess (tok TEXT PRIMARY KEY, uid INTEGER NOT NULL, ip TEXT NOT NULL, agent TEXT NOT NULL, created INTEGER NOT NULL, seen INTEGER NOT NULL);
      CREATE TABLE IF NOT EXISTS audit (id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, uid INTEGER NOT NULL, act TEXT NOT NULL, col TEXT NOT NULL, rid TEXT NOT NULL, info TEXT NOT NULL);
      CREATE INDEX IF NOT EXISTS audit_at ON audit(at);").map_err(|e| e.to_string())?;
    *db() = Some((c, key));
    Ok(())
}
pub fn is_open() -> bool { db().is_some() }

macro_rules! with { ($g:ident, $c:ident, $k:ident, $e:expr) => {{ let $g = db(); match $g.as_ref() { Some(($c, $k)) => { let _ = &$k; $e } None => Default::default() } }} }

/// کلید تازه: همهٔ اسناد در یک تراکنش با کلید تازه دوباره رمز می‌شوند. خروجی: تعداد اسناد
pub fn rekey(newk: [u8; 32]) -> Result<usize, String> {
    let mut g = db();
    let (c, k) = g.as_mut().ok_or("db closed")?;
    let old: [u8; 32] = *k;
    let tx = c.transaction().map_err(|e| e.to_string())?;
    let rows: Vec<(String, String, Vec<u8>)> = {
        let mut st = tx.prepare("SELECT col, rid, data FROM docs WHERE data IS NOT NULL").map_err(|e| e.to_string())?;
        let it = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?))).map_err(|e| e.to_string())?;
        it.filter_map(|x| x.ok()).collect()
    };
    let mut n = 0usize;
    for (col, rid, b) in rows {
        let plain = crate::seal::open(&old, &b).ok_or_else(|| format!("سند {col}/{rid} با کلید فعلی باز نشد"))?;
        tx.execute("UPDATE docs SET data=?1 WHERE col=?2 AND rid=?3", params![crate::seal::seal(&newk, &plain), col, rid]).map_err(|e| e.to_string())?;
        n += 1;
    }
    tx.commit().map_err(|e| e.to_string())?;
    *k = newk;
    Ok(n)
}
/// آیا این کلید اسناد دیتابیس را باز می‌کند؟ (دیتابیس خالی = بله)
pub fn key_ok(key: &[u8; 32]) -> bool {
    with!(g, c, k, {
        match c.query_row("SELECT data FROM docs WHERE data IS NOT NULL LIMIT 1", [], |r| r.get::<_, Vec<u8>>(0)).optional() {
            Ok(Some(b)) => crate::seal::open(key, &b).is_some(),
            _ => true,
        }
    })
}


pub fn get(col: &str, rid: &str) -> Option<Doc> {
    with!(g, c, k, {
        c.query_row("SELECT rev, by_uid, owner, del, data FROM docs WHERE col=?1 AND rid=?2", params![col, rid], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, Option<Vec<u8>>>(4)?))
        }).optional().ok().flatten().map(|(rev, by, owner, del, data)| Doc { rev: rev as u64, by: by as u32, owner: owner as u32, del: del == 1,
            data: data.and_then(|b| crate::seal::open(k, &b)).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default() })
    })
}
pub fn head() -> u64 { with!(g, c, k, c.query_row("SELECT COALESCE(MAX(rev),0) FROM docs", [], |r| r.get::<_, i64>(0)).map(|v| v as u64).unwrap_or(0)) }
pub fn count() -> usize { with!(g, c, k, c.query_row("SELECT COUNT(*) FROM docs WHERE del=0", [], |r| r.get::<_, i64>(0)).map(|v| v as usize).unwrap_or(0)) }

/// چند سند در یک تراکنش؛ هر کدام شمارهٔ تغییر تازه می‌گیرد. خروجی: آخرین شماره
pub fn put_many(items: &[Put]) -> Result<u64, String> {
    let mut g = db();
    let (c, k) = g.as_mut().ok_or("db closed")?;
    let tx = c.transaction().map_err(|e| e.to_string())?;
    let mut rev: i64 = tx.query_row("SELECT COALESCE(MAX(rev),0) FROM docs", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    for p in items {
        rev += 1;
        let data: Option<Vec<u8>> = if p.del { None } else { Some(crate::seal::seal(k, p.data.as_bytes())) };
        tx.execute("INSERT INTO docs (col, rid, rev, by_uid, owner, del, data) VALUES (?1,?2,?3,?4,?5,?6,?7)
            ON CONFLICT(col, rid) DO UPDATE SET rev=excluded.rev, by_uid=excluded.by_uid, del=excluded.del, data=excluded.data",
            params![p.col, p.rid, rev, p.by as i64, p.owner as i64, p.del as i64, data]).map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(rev as u64)
}
/// تغییرات بعد از since؛ کاربر «فقط کارهای خودش» اسناد خصوصی دیگران را نمی‌گیرد
pub fn pull(since: u64, max_n: usize, max_bytes: usize, me: u32, own_only: bool) -> (Vec<(String, String, Doc)>, bool) {
    with!(g, c, k, {
        let mut out = vec![]; let mut more = false; let mut bytes = 0usize;
        if let Ok(mut st) = c.prepare("SELECT col, rid, rev, by_uid, owner, del, data FROM docs WHERE rev>?1 ORDER BY rev LIMIT ?2") {
            let mut cur = since;
            'outer: loop {
                let rows: Vec<(String, String, i64, i64, i64, i64, Option<Vec<u8>>)> = match st.query_map(params![cur as i64, 2000i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))) {
                    Ok(it) => it.filter_map(|x| x.ok()).collect(), Err(_) => break };
                if rows.is_empty() { break; }
                for (col, rid, rev, by, owner, del, data) in rows {
                    cur = rev as u64;
                    if since == 0 && del == 1 { continue; }
                    if own_only && PRIVATE.contains(&col.as_str()) && owner as u32 != me && !(col == "_") { continue; }
                    if out.len() >= max_n || bytes > max_bytes { more = true; break 'outer; }
                    let d = data.and_then(|b| crate::seal::open(k, &b)).and_then(|v| String::from_utf8(v).ok()).unwrap_or_default();
                    bytes += d.len();
                    out.push((col, rid, Doc { rev: rev as u64, by: by as u32, owner: owner as u32, del: del == 1, data: d }));
                }
            }
        }
        (out, more)
    })
}
pub fn users() -> Vec<User> {
    with!(g, c, k, {
        let mut v = vec![];
        if let Ok(mut st) = c.prepare("SELECT uid, user, name, salt, hash, admin, active, own_only, perms FROM users ORDER BY uid") {
            if let Ok(it) = st.query_map([], |r| Ok(User { uid: r.get::<_, i64>(0)? as u32, user: r.get(1)?, name: r.get(2)?, salt: r.get(3)?, hash: r.get(4)?,
                admin: r.get::<_, i64>(5)? == 1, active: r.get::<_, i64>(6)? == 1, own_only: r.get::<_, i64>(7)? == 1, perms: r.get(8)? })) { v = it.filter_map(|x| x.ok()).collect(); }
        }
        v
    })
}
pub fn set_users(u: &[User]) -> Result<(), String> {
    let mut g = db(); let (c, _) = g.as_mut().ok_or("db closed")?;
    let tx = c.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM users", []).map_err(|e| e.to_string())?;
    for x in u {
        tx.execute("INSERT INTO users (uid, user, name, salt, hash, admin, active, own_only, perms) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![x.uid as i64, x.user, x.name, x.salt, x.hash, x.admin as i64, x.active as i64, x.own_only as i64, x.perms]).map_err(|e| e.to_string())?;
    }
    tx.execute("DELETE FROM sess WHERE uid<>0 AND uid NOT IN (SELECT uid FROM users WHERE active=1)", []).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}
pub fn sess_add(tok: &str, uid: u32, ip: &str, agent: &str) { with!(g, c, k, { let _ = c.execute("INSERT OR REPLACE INTO sess (tok, uid, ip, agent, created, seen) VALUES (?1,?2,?3,?4,?5,?5)", params![tok, uid as i64, ip, agent, now() as i64]); }) }
pub fn sess_get(tok: &str) -> Option<u32> { with!(g, c, k, c.query_row("SELECT uid FROM sess WHERE tok=?1", params![tok], |r| r.get::<_, i64>(0)).optional().ok().flatten().map(|v| v as u32)) }
pub fn sess_seen(tok: &str, ip: &str) { with!(g, c, k, { let _ = c.execute("UPDATE sess SET seen=?1, ip=CASE WHEN ?2='' OR ?2='ipc' THEN ip ELSE ?2 END WHERE tok=?3", params![now() as i64, ip, tok]); }) }
/// ورود دوباره از همان دستگاه: نشست‌های قبلی همان کاربر روی همان دستگاه پاک شود (در «آنلاین‌ها» تکراری نیاید)
pub fn sess_del_same(uid: u32, ip: &str, agent: &str) { with!(g, c, k, { let _ = c.execute("DELETE FROM sess WHERE uid=?1 AND ip=?2 AND agent=?3", params![uid as i64, ip, agent]); }) }
pub fn sess_del(tok: &str) { with!(g, c, k, { let _ = c.execute("DELETE FROM sess WHERE tok=?1", params![tok]); }) }
pub fn sess_del_uid(uid: u32) { with!(g, c, k, { let _ = c.execute("DELETE FROM sess WHERE uid=?1", params![uid as i64]); }) }
pub fn sess_list() -> Vec<Sess> {
    with!(g, c, k, {
        let mut v = vec![];
        if let Ok(mut st) = c.prepare("SELECT tok, uid, ip, agent, created, seen FROM sess WHERE uid<>0 ORDER BY seen DESC") {
            if let Ok(it) = st.query_map([], |r| Ok(Sess { tok: r.get(0)?, uid: r.get::<_, i64>(1)? as u32, ip: r.get(2)?, agent: r.get(3)?, created: r.get::<_, i64>(4)? as u64, seen: r.get::<_, i64>(5)? as u64 })) { v = it.filter_map(|x| x.ok()).collect(); }
        }
        v
    })
}
pub fn audit(uid: u32, act: &str, col: &str, rid: &str, info: &str) {
    with!(g, c, k, { let _ = c.execute("INSERT INTO audit (at, uid, act, col, rid, info) VALUES (?1,?2,?3,?4,?5,?6)", params![now() as i64, uid as i64, act, col, rid, info]); })
}
pub fn audit_list(uid: i64, from: u64, to: u64, limit: usize) -> Vec<Audit> {
    with!(g, c, k, {
        let mut v = vec![];
        if let Ok(mut st) = c.prepare("SELECT id, at, uid, act, col, rid, info FROM audit WHERE (?1<0 OR uid=?1) AND at>=?2 AND at<=?3 ORDER BY id DESC LIMIT ?4") {
            if let Ok(it) = st.query_map(params![uid, from as i64, to as i64, limit as i64], |r| Ok(Audit { id: r.get::<_, i64>(0)? as u64, at: r.get::<_, i64>(1)? as u64, uid: r.get::<_, i64>(2)? as u32, act: r.get(3)?, col: r.get(4)?, rid: r.get(5)?, info: r.get(6)? })) { v = it.filter_map(|x| x.ok()).collect(); }
        }
        v
    })
}
pub fn audit_prune(before: u64) { with!(g, c, k, { let _ = c.execute("DELETE FROM audit WHERE at<?1", params![before as i64]); }) }
pub fn meta(key: &str) -> Option<String> { with!(g, c, k, c.query_row("SELECT v FROM meta WHERE k=?1", params![key], |r| r.get::<_, String>(0)).optional().ok().flatten()) }
pub fn meta_set(key: &str, v: &str) { with!(g, c, k, { let _ = c.execute("INSERT OR REPLACE INTO meta (k, v) VALUES (?1,?2)", params![key, v]); }) }
/// نسخهٔ پشتیبان کامل و سازگار (حتی وقتی کاربران کار می‌کنند)
pub fn backup(to: &Path) -> Result<(), String> {
    let g = db(); let (c, _) = g.as_ref().ok_or("db closed")?;
    let _ = std::fs::remove_file(to);
    c.execute("VACUUM INTO ?1", params![to.to_string_lossy().to_string()]).map(|_| ()).map_err(|e| e.to_string())
}
