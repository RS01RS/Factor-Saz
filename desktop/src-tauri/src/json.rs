//! JSON کوچک (فقط کتابخانهٔ استاندارد) برای بررسی دسترسی‌ها روی سرور شبکه
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum V { Null, Bool(bool), Num(String), Str(String), Arr(Vec<V>), Obj(BTreeMap<String, V>) }

impl V {
    pub fn get(&self, k: &str) -> Option<&V> { if let V::Obj(m) = self { m.get(k) } else { None } }
    pub fn str(&self) -> Option<&str> { if let V::Str(s) = self { Some(s) } else { None } }
    pub fn arr(&self) -> Option<&Vec<V>> { if let V::Arr(a) = self { Some(a) } else { None } }
    pub fn obj(&self) -> Option<&BTreeMap<String, V>> { if let V::Obj(m) = self { Some(m) } else { None } }
    /// همان سند بدون این کلیدها (برای مقایسه)
    pub fn without(&self, keys: &[&str]) -> V {
        match self { V::Obj(m) => V::Obj(m.iter().filter(|(k, _)| !keys.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()), x => x.clone() }
    }
}

pub fn parse(s: &str) -> Option<V> {
    let b = s.as_bytes();
    let mut i = 0;
    let v = val(b, &mut i, 0)?;
    ws(b, &mut i);
    if i == b.len() { Some(v) } else { None }
}
fn ws(b: &[u8], i: &mut usize) { while *i < b.len() && matches!(b[*i], b' ' | b'\n' | b'\r' | b'\t') { *i += 1; } }
fn val(b: &[u8], i: &mut usize, d: usize) -> Option<V> {
    if d > 64 { return None; }
    ws(b, i);
    match *b.get(*i)? {
        b'n' => lit(b, i, "null", V::Null),
        b't' => lit(b, i, "true", V::Bool(true)),
        b'f' => lit(b, i, "false", V::Bool(false)),
        b'"' => string(b, i).map(V::Str),
        b'[' => {
            *i += 1; let mut a = vec![]; ws(b, i);
            if b.get(*i) == Some(&b']') { *i += 1; return Some(V::Arr(a)); }
            loop { a.push(val(b, i, d + 1)?); ws(b, i); match b.get(*i)? { b',' => *i += 1, b']' => { *i += 1; return Some(V::Arr(a)); } _ => return None } }
        }
        b'{' => {
            *i += 1; let mut m = BTreeMap::new(); ws(b, i);
            if b.get(*i) == Some(&b'}') { *i += 1; return Some(V::Obj(m)); }
            loop {
                ws(b, i); if b.get(*i) != Some(&b'"') { return None; }
                let k = string(b, i)?; ws(b, i); if b.get(*i) != Some(&b':') { return None; } *i += 1;
                let v = val(b, i, d + 1)?; m.insert(k, v); ws(b, i);
                match b.get(*i)? { b',' => *i += 1, b'}' => { *i += 1; return Some(V::Obj(m)); } _ => return None }
            }
        }
        c if c == b'-' || c.is_ascii_digit() => {
            let st = *i; *i += 1;
            while *i < b.len() && (b[*i].is_ascii_digit() || matches!(b[*i], b'.' | b'e' | b'E' | b'+' | b'-')) { *i += 1; }
            let t = std::str::from_utf8(&b[st..*i]).ok()?;
            // عددها را یکسان نگه می‌داریم تا 1 و 1.0 برابر باشند
            Some(V::Num(t.parse::<f64>().map(|f| format!("{}", f)).unwrap_or_else(|_| t.to_string())))
        }
        _ => None,
    }
}
fn lit(b: &[u8], i: &mut usize, w: &str, v: V) -> Option<V> { if b[*i..].starts_with(w.as_bytes()) { *i += w.len(); Some(v) } else { None } }
fn string(b: &[u8], i: &mut usize) -> Option<String> {
    *i += 1; let mut o: Vec<u8> = vec![];
    while *i < b.len() {
        let c = b[*i];
        if c == b'"' { *i += 1; return String::from_utf8(o).ok(); }
        if c == b'\\' {
            *i += 1; let e = *b.get(*i)?;
            match e {
                b'"' => o.push(b'"'), b'\\' => o.push(b'\\'), b'/' => o.push(b'/'), b'b' => o.push(8), b'f' => o.push(12), b'n' => o.push(b'\n'), b'r' => o.push(b'\r'), b't' => o.push(b'\t'),
                b'u' => {
                    let h = |i: usize| -> Option<u32> { u32::from_str_radix(std::str::from_utf8(b.get(i..i + 4)?).ok()?, 16).ok() };
                    let mut cp = h(*i + 1)?; *i += 4;
                    if (0xD800..0xDC00).contains(&cp) && b.get(*i + 1) == Some(&b'\\') && b.get(*i + 2) == Some(&b'u') {
                        if let Some(lo) = h(*i + 3) { if (0xDC00..0xE000).contains(&lo) { cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00); *i += 6; } }
                    }
                    let ch = char::from_u32(cp).unwrap_or('\u{FFFD}'); let mut buf = [0u8; 4]; o.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                _ => return None,
            }
            *i += 1; continue;
        }
        o.push(c); *i += 1;
    }
    None
}
