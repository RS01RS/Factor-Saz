//! رمزنگاری اطلاعات دیتابیس سرور شبکه: ChaCha20 (RFC 8439) + HMAC-SHA256 (رمز-بعد-امضا)
//! فقط کتابخانهٔ استاندارد. اگر کسی فقط فایل دیتابیس را کپی کند، بدون کلید (که جای دیگری است) چیزی نمی‌خواند.
use crate::lan::sha256;

fn qr(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]); s[d] ^= s[a]; s[d] = s[d].rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]); s[b] ^= s[c]; s[b] = s[b].rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]); s[d] ^= s[a]; s[d] = s[d].rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]); s[b] ^= s[c]; s[b] = s[b].rotate_left(7);
}
fn block(key: &[u8; 32], ctr: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut s = [0u32; 16];
    s[0] = 0x61707865; s[1] = 0x3320646e; s[2] = 0x79622d32; s[3] = 0x6b206574;
    for i in 0..8 { s[4 + i] = u32::from_le_bytes([key[4 * i], key[4 * i + 1], key[4 * i + 2], key[4 * i + 3]]); }
    s[12] = ctr;
    for i in 0..3 { s[13 + i] = u32::from_le_bytes([nonce[4 * i], nonce[4 * i + 1], nonce[4 * i + 2], nonce[4 * i + 3]]); }
    let mut w = s;
    for _ in 0..10 { qr(&mut w, 0, 4, 8, 12); qr(&mut w, 1, 5, 9, 13); qr(&mut w, 2, 6, 10, 14); qr(&mut w, 3, 7, 11, 15);
        qr(&mut w, 0, 5, 10, 15); qr(&mut w, 1, 6, 11, 12); qr(&mut w, 2, 7, 8, 13); qr(&mut w, 3, 4, 9, 14); }
    let mut o = [0u8; 64];
    for i in 0..16 { o[4 * i..4 * i + 4].copy_from_slice(&w[i].wrapping_add(s[i]).to_le_bytes()); }
    o
}
pub fn chacha20(key: &[u8; 32], nonce: &[u8; 12], ctr0: u32, data: &mut [u8]) {
    for (n, ch) in data.chunks_mut(64).enumerate() { let k = block(key, ctr0.wrapping_add(n as u32), nonce); for (i, b) in ch.iter_mut().enumerate() { *b ^= k[i]; } }
}
pub fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 { k[..32].copy_from_slice(&sha256(key)); } else { k[..key.len()].copy_from_slice(key); }
    let mut i = Vec::with_capacity(64 + msg.len()); i.extend(k.iter().map(|x| x ^ 0x36)); i.extend_from_slice(msg);
    let ih = sha256(&i);
    let mut o = Vec::with_capacity(96); o.extend(k.iter().map(|x| x ^ 0x5c)); o.extend_from_slice(&ih);
    sha256(&o)
}
fn keys(master: &[u8; 32]) -> ([u8; 32], [u8; 32]) { (hmac(master, b"tazmin-enc"), hmac(master, b"tazmin-mac")) }
fn nonce() -> [u8; 12] {
    use std::collections::hash_map::RandomState; use std::hash::{BuildHasher, Hasher};
    let mut n = [0u8; 12];
    let mut h = RandomState::new().build_hasher(); h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let a = h.finish(); let mut h2 = RandomState::new().build_hasher(); h2.write_u64(a); let b = h2.finish();
    n[..8].copy_from_slice(&a.to_le_bytes()); n[8..].copy_from_slice(&b.to_le_bytes()[..4]); n
}
/// خروجی: «ت1» + nonce(12) + متن رمزشده + امضا(16)
pub fn seal(master: &[u8; 32], plain: &[u8]) -> Vec<u8> {
    let (ek, mk) = keys(master); let n = nonce();
    let mut c = plain.to_vec(); chacha20(&ek, &n, 1, &mut c);
    let mut o = Vec::with_capacity(2 + 12 + c.len() + 16); o.extend_from_slice(b"T1"); o.extend_from_slice(&n); o.extend_from_slice(&c);
    let t = hmac(&mk, &o); o.extend_from_slice(&t[..16]); o
}
pub fn open(master: &[u8; 32], b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 30 || &b[..2] != b"T1" { return None; }
    let (ek, mk) = keys(master);
    let (body, tag) = b.split_at(b.len() - 16);
    let t = hmac(&mk, body);
    if t[..16].iter().zip(tag).fold(0u8, |a, (x, y)| a | (x ^ y)) != 0 { return None; }
    let mut n = [0u8; 12]; n.copy_from_slice(&body[2..14]);
    let mut c = body[14..].to_vec(); chacha20(&ek, &n, 1, &mut c); Some(c)
}
