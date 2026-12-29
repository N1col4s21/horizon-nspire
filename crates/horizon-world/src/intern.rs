//! Interned block-state strings (horizon-nspire).
//!
//! A registry of 35,723 states names only 1,286 blocks, 93 property keys and
//! 153 values, yet every `BlockState` kept its own `String` name and
//! `BTreeMap<String, String>`: about 660 bytes a state, 23.6 MiB in all, more
//! than a TI-Nspire's whole heap. Here each string exists once ([`Sym`]) and
//! each distinct property list exists once ([`Props`]), so a state is two
//! pointers. Interned values are never freed: the vocabulary is the
//! registry's, so it stays small.
use std::{
    borrow::Borrow,
    cmp::Ordering,
    collections::HashSet,
    fmt,
    hash::{Hash, Hasher},
    ops::Deref,
    sync::{Mutex, OnceLock},
};

fn strings() -> &'static Mutex<HashSet<&'static str>> {
    static S: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// horizon-nspire: empties the intern tables and hands over what they held
/// (each string and property list was `Box::leak`ed), for a program that
/// frees them at its very end on a system whose heap outlives the program
/// (Ndless: what a program leaves allocated is lost until a reset). Every
/// `Sym` and `Props` made so far must be gone or never used again first.
pub fn nspire_take_all() -> (Vec<&'static str>, Vec<&'static [(Sym, Sym)]>) {
    let strings = std::mem::take(&mut *strings().lock().unwrap_or_else(|e| e.into_inner()));
    let lists = std::mem::take(&mut *lists().lock().unwrap_or_else(|e| e.into_inner()));
    (strings.into_iter().collect(), lists.into_iter().collect())
}

/// An interned string: one copy per distinct value, compared by content.
#[derive(Clone, Copy)]
pub struct Sym(&'static str);

impl Sym {
    pub fn new(s: &str) -> Sym {
        let mut set = strings().lock().unwrap();
        if let Some(&found) = set.get(s) {
            return Sym(found);
        }
        let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
        set.insert(leaked);
        Sym(leaked)
    }
    pub fn as_str(&self) -> &'static str {
        self.0
    }
}
impl Deref for Sym {
    type Target = str;
    fn deref(&self) -> &str {
        self.0
    }
}
impl AsRef<str> for Sym {
    fn as_ref(&self) -> &str {
        self.0
    }
}
impl Borrow<str> for Sym {
    fn borrow(&self) -> &str {
        self.0
    }
}
impl Default for Sym {
    fn default() -> Self {
        Sym("")
    }
}
impl PartialEq for Sym {
    fn eq(&self, other: &Sym) -> bool {
        std::ptr::eq(self.0, other.0) || self.0 == other.0
    }
}
impl Eq for Sym {}
impl PartialOrd for Sym {
    fn partial_cmp(&self, other: &Sym) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Sym {
    fn cmp(&self, other: &Sym) -> Ordering {
        self.0.cmp(other.0)
    }
}
impl Hash for Sym {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.hash(h)
    }
}
impl PartialEq<str> for Sym {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}
impl PartialEq<&str> for Sym {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}
impl PartialEq<String> for Sym {
    fn eq(&self, other: &String) -> bool {
        self.0 == other.as_str()
    }
}
impl PartialEq<Sym> for str {
    fn eq(&self, other: &Sym) -> bool {
        self == other.0
    }
}
impl PartialEq<Sym> for &str {
    fn eq(&self, other: &Sym) -> bool {
        *self == other.0
    }
}
impl PartialEq<Sym> for String {
    fn eq(&self, other: &Sym) -> bool {
        self.as_str() == other.0
    }
}
impl fmt::Debug for Sym {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}
impl fmt::Display for Sym {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self.0, f)
    }
}
impl From<&str> for Sym {
    fn from(s: &str) -> Sym {
        Sym::new(s)
    }
}
impl From<&String> for Sym {
    fn from(s: &String) -> Sym {
        Sym::new(s)
    }
}
impl From<String> for Sym {
    fn from(s: String) -> Sym {
        Sym::new(&s)
    }
}
impl From<Sym> for String {
    fn from(s: Sym) -> String {
        s.0.to_owned()
    }
}

type Entry = (Sym, Sym);

fn lists() -> &'static Mutex<HashSet<&'static [Entry]>> {
    static L: OnceLock<Mutex<HashSet<&'static [Entry]>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

fn intern_list(sorted: Vec<Entry>) -> &'static [Entry] {
    if sorted.is_empty() {
        return &[];
    }
    let mut set = lists().lock().unwrap();
    if let Some(&found) = set.get(sorted.as_slice()) {
        return found;
    }
    let leaked: &'static [Entry] = Box::leak(sorted.into_boxed_slice());
    set.insert(leaked);
    leaked
}

/// A block state's properties: an interned list sorted by key, with the
/// `BTreeMap<String, String>` methods the code base uses. Changing one
/// (`insert`, `remove`) interns the changed list.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Props(&'static [Entry]);

impl Props {
    pub fn new() -> Props {
        Props(&[])
    }
    fn from_unsorted(mut entries: Vec<Entry>) -> Props {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        // later duplicates win, like repeated BTreeMap inserts
        let mut out: Vec<Entry> = Vec::with_capacity(entries.len());
        for e in entries {
            match out.last_mut() {
                Some(last) if last.0 == e.0 => *last = e,
                _ => out.push(e),
            }
        }
        Props(intern_list(out))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn find(&self, key: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(k, _)| k.as_str().cmp(key))
    }
    pub fn get(&self, key: &str) -> Option<&Sym> {
        self.find(key).ok().map(|i| &self.0[i].1)
    }
    pub fn get_key_value(&self, key: &str) -> Option<(&Sym, &Sym)> {
        self.find(key).ok().map(|i| (&self.0[i].0, &self.0[i].1))
    }
    pub fn contains_key(&self, key: &str) -> bool {
        self.find(key).is_ok()
    }
    /// Concrete `Sym`s so `insert("waterlogged".into(), "true".into())` infers.
    pub fn insert(&mut self, key: Sym, value: Sym) -> Option<Sym> {
        let mut v = self.0.to_vec();
        let old = match self.find(&key) {
            Ok(i) => Some(std::mem::replace(&mut v[i].1, value)),
            Err(i) => {
                v.insert(i, (key, value));
                None
            }
        };
        self.0 = intern_list(v);
        old
    }
    pub fn remove(&mut self, key: &str) -> Option<Sym> {
        let i = self.find(key).ok()?;
        let mut v = self.0.to_vec();
        let (_, old) = v.remove(i);
        self.0 = intern_list(v);
        Some(old)
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&Sym, &mut Sym) -> bool) {
        let mut v = self.0.to_vec();
        v.retain_mut(|(k, val)| keep(k, val));
        self.0 = intern_list(v);
    }
    pub fn clear(&mut self) {
        self.0 = &[];
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&Sym, &Sym)> + ExactSizeIterator + Clone {
        self.0.iter().map(|(k, v)| (k, v))
    }
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &Sym> + ExactSizeIterator + Clone {
        self.0.iter().map(|(k, _)| k)
    }
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &Sym> + ExactSizeIterator + Clone {
        self.0.iter().map(|(_, v)| v)
    }
    pub fn first_key_value(&self) -> Option<(&Sym, &Sym)> {
        self.0.first().map(|(k, v)| (k, v))
    }
    pub fn as_slice(&self) -> &'static [(Sym, Sym)] {
        self.0
    }
}
impl fmt::Debug for Props {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}
impl<K: Into<Sym>, V: Into<Sym>> FromIterator<(K, V)> for Props {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Props {
        Props::from_unsorted(iter.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }
}
impl<K: Into<Sym>, V: Into<Sym>> Extend<(K, V)> for Props {
    fn extend<I: IntoIterator<Item = (K, V)>>(&mut self, iter: I) {
        let mut v = self.0.to_vec();
        v.extend(iter.into_iter().map(|(k, val)| (k.into(), val.into())));
        *self = Props::from_unsorted(v);
    }
}
impl<'a> IntoIterator for &'a Props {
    type Item = (&'a Sym, &'a Sym);
    type IntoIter = std::iter::Map<std::slice::Iter<'a, Entry>, fn(&'a Entry) -> (&'a Sym, &'a Sym)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(|(k, v)| (k, v))
    }
}
impl IntoIterator for Props {
    type Item = (Sym, Sym);
    type IntoIter = std::iter::Copied<std::slice::Iter<'static, Entry>>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().copied()
    }
}
impl<K: Into<Sym>, V: Into<Sym>> From<std::collections::BTreeMap<K, V>> for Props {
    fn from(m: std::collections::BTreeMap<K, V>) -> Props {
        m.into_iter().collect()
    }
}
impl<const N: usize, K: Into<Sym>, V: Into<Sym>> From<[(K, V); N]> for Props {
    fn from(a: [(K, V); N]) -> Props {
        a.into_iter().collect()
    }
}
impl PartialEq<std::collections::BTreeMap<String, String>> for Props {
    fn eq(&self, other: &std::collections::BTreeMap<String, String>) -> bool {
        // both are sorted by key
        self.0.len() == other.len()
            && self.0.iter().zip(other).all(|((k, v), (ok, ov))| k == ok && v == ov)
    }
}
impl serde::Serialize for Sym {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.0)
    }
}
impl serde::Serialize for Props {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter().map(|(k, v)| (k.as_str(), v.as_str())))
    }
}
impl std::ops::Index<&str> for Props {
    type Output = Sym;
    fn index(&self, key: &str) -> &Sym {
        self.get(key).expect("no such block property")
    }
}
