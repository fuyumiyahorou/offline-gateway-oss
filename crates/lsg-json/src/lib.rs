//! Copy-on-write JSON objects for account proposals. Row shapes share ordered
//! field names. Numeric parsing, serialization and text escaping use serde_json.
use serde::{
    Deserialize, Deserializer as De, Serialize, Serializer,
    de::{DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
pub use serde_json::{
    Deserializer, Error, Number, Result, from_reader, from_slice, from_str, to_string,
    to_string_pretty, to_vec, to_vec_pretty, to_writer, value,
};
use std::{
    fmt,
    ops::{Index, IndexMut},
    sync::Arc,
};
#[macro_export]
macro_rules! json{
 ($($tokens:tt)+)=>{$crate::Value::from($crate::literal!($($tokens)+))};
}
#[doc(hidden)]
pub use serde_json::json as literal;
pub fn from_value<T: DeserializeOwned>(v: Value) -> Result<T> {
    from_slice(&to_vec(&v)?)
}
pub fn to_value<T: Serialize>(v: T) -> Result<Value> {
    serde_json::to_value(v).map(Into::into)
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Number(Number),
    String(Box<str>),
    Array(Array),
    Object(Map<String, Value>),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Array(Arc<Vec<Value>>);
impl Array {
    pub fn into_vec(self) -> Vec<Value> {
        Arc::unwrap_or_clone(self.0)
    }
}
impl From<Vec<Value>> for Array {
    fn from(v: Vec<Value>) -> Self {
        Self(Arc::new(v))
    }
}
impl FromIterator<Value> for Array {
    fn from_iter<I: IntoIterator<Item = Value>>(i: I) -> Self {
        Vec::from_iter(i).into()
    }
}
impl std::ops::Deref for Array {
    type Target = Vec<Value>;
    fn deref(&self) -> &Vec<Value> {
        &self.0
    }
}
impl std::ops::DerefMut for Array {
    fn deref_mut(&mut self) -> &mut Vec<Value> {
        Arc::make_mut(&mut self.0)
    }
}
impl<'a> IntoIterator for &'a Array {
    type Item = &'a Value;
    type IntoIter = std::slice::Iter<'a, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
impl<'a> IntoIterator for &'a mut Array {
    type Item = &'a mut Value;
    type IntoIter = std::slice::IterMut<'a, Value>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}
impl From<serde_json::Value> for Value {
    fn from(v: serde_json::Value) -> Self {
        use serde_json::Value as V;
        match v {
            V::Null => Self::Null,
            V::Bool(b) => Self::Bool(b),
            V::Number(n) => Self::Number(n),
            V::String(s) => Self::String(s.into()),
            V::Array(a) => Self::Array(a.into_iter().map(Into::into).collect()),
            V::Object(o) => Self::Object(o.into_iter().map(|(k, v)| (k, v.into())).collect()),
        }
    }
}
impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match self {
            Self::Null => s.serialize_unit(),
            Self::Bool(b) => b.serialize(s),
            Self::Number(n) => n.serialize(s),
            Self::String(t) => t.serialize(s),
            Self::Array(a) => a.serialize(s),
            Self::Object(o) => o.serialize(s),
        }
    }
}
struct Reader;
impl<'de> Visitor<'de> for Reader {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_none<E>(self) -> std::result::Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, b: bool) -> std::result::Result<Value, E> {
        Ok(Value::Bool(b))
    }
    fn visit_u64<E>(self, n: u64) -> std::result::Result<Value, E> {
        Ok(Value::Number(n.into()))
    }
    fn visit_i64<E>(self, n: i64) -> std::result::Result<Value, E> {
        Ok(Value::Number(n.into()))
    }
    fn visit_f64<E>(self, n: f64) -> std::result::Result<Value, E> {
        Ok(Number::from_f64(n).map(Value::Number).unwrap_or_default())
    }
    fn visit_str<E>(self, v: &str) -> std::result::Result<Value, E> {
        Ok(Value::String(v.into()))
    }
    fn visit_string<E>(self, v: String) -> std::result::Result<Value, E> {
        Ok(Value::String(v.into()))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> std::result::Result<Value, A::Error> {
        let mut out = Vec::with_capacity(a.size_hint().unwrap_or(0).min(4096));
        while let Some(x) = a.next_element()? {
            out.push(x)
        }
        Ok(Value::Array(out.into()))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> std::result::Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some((k, v)) = a.next_entry()? {
            out.insert(k, v);
        }
        out.share();
        Ok(Value::Object(out))
    }
}
impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: De<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        d.deserialize_any(Reader)
    }
}
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&to_string(self).map_err(|_| fmt::Error)?)
    }
}
#[derive(Clone, Default, Debug)]
pub struct Map<K, V> {
    keys: Arc<Shape<K>>,
    values: Arc<Vec<V>>,
}
#[derive(Clone, Default, Debug)]
struct Shape<K> {
    names: Vec<K>,
    source: Option<Arc<dyn Lookup>>,
}
impl<K> std::ops::Deref for Shape<K> {
    type Target = Vec<K>;
    fn deref(&self) -> &Vec<K> {
        &self.names
    }
}
/// Read-through fields are not serialized or enumerated. Only immutable
/// top-level lookups can consult the external catalogue.
pub trait Lookup: fmt::Debug + Send + Sync {
    fn lookup(&self, k: &str) -> Option<&Value>;
    fn group(&self, k: &str, id: i64) -> Result<Value>;
}
type Object = Map<String, Value>;
impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        if self.keys.names == other.keys.names {
            return self.values == other.values;
        }
        self.len() == other.len() && self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}
impl Eq for Object {}
impl Serialize for Object {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_map(self.iter())
    }
}
impl<'de> Deserialize<'de> for Object {
    fn deserialize<D: De<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        if let Value::Object(m) = d.deserialize_map(Reader)? {
            Ok(m)
        } else {
            Err(serde::de::Error::custom("expected object"))
        }
    }
}
impl Object {
    pub fn set_lookup(&mut self, source: Option<Arc<dyn Lookup>>) {
        Arc::make_mut(&mut self.keys).source = source;
    }
    pub fn source(&self) -> Option<&dyn Lookup> {
        self.keys.source.as_deref()
    }
    pub fn new() -> Self {
        Self::default()
    }
    fn share(&mut self) {
        use std::{
            cell::RefCell,
            hash::{DefaultHasher, Hash, Hasher},
        };
        thread_local! {static SHAPES:RefCell<Vec<Option<Arc<Shape<String>>>>>=RefCell::new(vec![None;1024]);}
        self.keys_mut().shrink_to_fit();
        Arc::make_mut(&mut self.values).shrink_to_fit();
        if self.len() > 128 || self.keys.iter().any(|s| s.len() > 80) {
            return;
        }
        let mut h = DefaultHasher::new();
        self.keys.hash(&mut h);
        SHAPES.with(|pool| {
            let mut pool = pool.borrow_mut();
            let slot = &mut pool[h.finish() as usize % 1024];
            if let Some(k) = slot
                && k.names == self.keys.names
            {
                self.keys = k.clone();
            } else {
                *slot = Some(self.keys.clone());
            }
        });
    }
    fn keys_mut(&mut self) -> &mut Vec<String> {
        &mut Arc::make_mut(&mut self.keys).names
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn keys(&self) -> std::slice::Iter<'_, String> {
        self.keys.iter()
    }
    pub fn values(&self) -> std::slice::Iter<'_, Value> {
        self.values.iter()
    }
    pub fn values_mut(&mut self) -> std::slice::IterMut<'_, Value> {
        Arc::make_mut(&mut self.values).iter_mut()
    }
    pub fn iter(&self) -> <&Self as IntoIterator>::IntoIter {
        self.into_iter()
    }
    pub fn iter_mut(&mut self) -> <&mut Self as IntoIterator>::IntoIter {
        self.into_iter()
    }
    fn pos(&self, k: &str) -> Option<usize> {
        self.keys.iter().position(|s| s == k)
    }
    pub fn contains_key(&self, k: &str) -> bool {
        self.pos(k).is_some()
    }
    pub fn get(&self, k: &str) -> Option<&Value> {
        if let Some(i) = self.pos(k) {
            self.values.get(i)
        } else {
            self.keys.source.as_ref()?.lookup(k)
        }
    }
    pub fn get_mut(&mut self, k: &str) -> Option<&mut Value> {
        let i = self.pos(k)?;
        Arc::make_mut(&mut self.values).get_mut(i)
    }
    pub fn insert(&mut self, k: String, v: Value) -> Option<Value> {
        if let Some(i) = self.pos(&k) {
            return Some(std::mem::replace(
                &mut Arc::make_mut(&mut self.values)[i],
                v,
            ));
        }
        self.keys_mut().push(k);
        Arc::make_mut(&mut self.values).push(v);
        None
    }
    pub fn remove(&mut self, k: &str) -> Option<Value> {
        let i = self.pos(k)?;
        self.keys_mut().remove(i);
        Some(Arc::make_mut(&mut self.values).remove(i))
    }
    pub fn retain(&mut self, mut pred: impl FnMut(&String, &mut Value) -> bool) {
        let mut i = 0;
        let keys = &mut Arc::make_mut(&mut self.keys).names;
        Arc::make_mut(&mut self.values).retain_mut(|v| {
            if pred(&keys[i], v) {
                i += 1;
                true
            } else {
                keys.remove(i);
                false
            }
        })
    }
    pub fn clear(&mut self) {
        *self = Self::new()
    }
}
impl<'a> IntoIterator for &'a Object {
    type Item = (&'a String, &'a Value);
    type IntoIter = std::iter::Zip<std::slice::Iter<'a, String>, std::slice::Iter<'a, Value>>;
    fn into_iter(self) -> Self::IntoIter {
        self.keys().zip(self.values())
    }
}
impl<'a> IntoIterator for &'a mut Object {
    type Item = (&'a String, &'a mut Value);
    type IntoIter = std::iter::Zip<std::slice::Iter<'a, String>, std::slice::IterMut<'a, Value>>;
    fn into_iter(self) -> Self::IntoIter {
        self.keys
            .iter()
            .zip(Arc::make_mut(&mut self.values).iter_mut())
    }
}
impl IntoIterator for Object {
    type Item = (String, Value);
    type IntoIter = std::iter::Zip<std::vec::IntoIter<String>, std::vec::IntoIter<Value>>;
    fn into_iter(self) -> Self::IntoIter {
        Arc::unwrap_or_clone(self.keys)
            .names
            .into_iter()
            .zip(Arc::unwrap_or_clone(self.values))
    }
}
impl Extend<(String, Value)> for Object {
    fn extend<I: IntoIterator<Item = (String, Value)>>(&mut self, iter: I) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}
impl FromIterator<(String, Value)> for Object {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> Self {
        let mut o = Self::new();
        o.extend(iter);
        o.share();
        o
    }
}
impl Index<&str> for Object {
    type Output = Value;
    fn index(&self, k: &str) -> &Value {
        self.get(k).expect("missing field")
    }
}
impl IndexMut<&str> for Object {
    fn index_mut(&mut self, k: &str) -> &mut Value {
        self.get_mut(k).expect("missing field")
    }
}
pub trait Key {
    fn lookup(self, v: &Value) -> Option<&Value>;
    fn lookup_mut(self, v: &mut Value, insert: bool) -> Option<&mut Value>;
}
impl Key for usize {
    fn lookup(self, v: &Value) -> Option<&Value> {
        v.as_array()?.get(self)
    }
    fn lookup_mut(self, v: &mut Value, _: bool) -> Option<&mut Value> {
        v.as_array_mut()?.get_mut(self)
    }
}
macro_rules! key {
    ($k:ty) => {
        impl Key for $k {
            fn lookup(self, v: &Value) -> Option<&Value> {
                v.as_object()?.get(self.as_ref())
            }
            fn lookup_mut(self, v: &mut Value, insert: bool) -> Option<&mut Value> {
                if insert && v.is_null() {
                    *v = Value::Object(Map::new());
                }
                let obj = v.as_object_mut()?;
                let k: &str = self.as_ref();
                if insert && !obj.contains_key(k) {
                    obj.insert(k.into(), Value::Null);
                }
                obj.get_mut(k)
            }
        }
    };
}
key!(&str);
key!(&String);
key!(String);
impl<K: Key> Index<K> for Value {
    type Output = Value;
    fn index(&self, k: K) -> &Value {
        self.get(k).unwrap_or(&Value::Null)
    }
}
impl<K: Key> IndexMut<K> for Value {
    fn index_mut(&mut self, k: K) -> &mut Value {
        k.lookup_mut(self, true).expect("invalid JSON index")
    }
}
impl Value {
    pub fn get(&self, k: impl Key) -> Option<&Self> {
        k.lookup(self)
    }
    pub fn get_mut(&mut self, k: impl Key) -> Option<&mut Self> {
        k.lookup_mut(self, false)
    }
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
    pub fn is_string(&self) -> bool {
        self.as_str().is_some()
    }
    pub fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }
    pub fn is_boolean(&self) -> bool {
        self.as_bool().is_some()
    }
    pub fn is_i64(&self) -> bool {
        self.as_i64().is_some()
    }
    pub fn is_u64(&self) -> bool {
        self.as_u64().is_some()
    }
    pub fn is_f64(&self) -> bool {
        matches!(self,Self::Number(n) if n.is_f64())
    }
    pub fn is_object(&self) -> bool {
        self.as_object().is_some()
    }
    pub fn is_array(&self) -> bool {
        self.as_array().is_some()
    }
    pub fn as_i64(&self) -> Option<i64> {
        if let Self::Number(n) = self {
            n.as_i64()
        } else {
            None
        }
    }
    pub fn as_u64(&self) -> Option<u64> {
        if let Self::Number(n) = self {
            n.as_u64()
        } else {
            None
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        if let Self::Number(n) = self {
            n.as_f64()
        } else {
            None
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        if let Self::String(s) = self {
            Some(s)
        } else {
            None
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(b) = self {
            Some(*b)
        } else {
            None
        }
    }
    pub fn as_array(&self) -> Option<&Vec<Self>> {
        if let Self::Array(a) = self {
            Some(a)
        } else {
            None
        }
    }
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Self>> {
        if let Self::Array(a) = self {
            Some(a)
        } else {
            None
        }
    }
    pub fn as_object(&self) -> Option<&Object> {
        if let Self::Object(o) = self {
            Some(o)
        } else {
            None
        }
    }
    pub fn as_object_mut(&mut self) -> Option<&mut Object> {
        if let Self::Object(o) = self {
            Some(o)
        } else {
            None
        }
    }
    pub fn pointer(&self, path: &str) -> Option<&Self> {
        if path.is_empty() {
            return Some(self);
        }
        path.strip_prefix('/')?.split('/').try_fold(self, |v, k| {
            if v.is_array() {
                v.get(k.parse::<usize>().ok()?)
            } else {
                v.get(k.replace("~1", "/").replace("~0", "~"))
            }
        })
    }
    pub fn pointer_mut(&mut self, path: &str) -> Option<&mut Self> {
        if path.is_empty() {
            return Some(self);
        }
        path.strip_prefix('/')?.split('/').try_fold(self, |v, k| {
            if v.is_array() {
                v.get_mut(k.parse::<usize>().ok()?)
            } else {
                v.get_mut(k.replace("~1", "/").replace("~0", "~"))
            }
        })
    }
}
impl PartialEq<str> for Value {
    fn eq(&self, v: &str) -> bool {
        self.as_str() == Some(v)
    }
}
impl PartialEq<&str> for Value {
    fn eq(&self, v: &&str) -> bool {
        self == *v
    }
}
impl PartialEq<String> for Value {
    fn eq(&self, v: &String) -> bool {
        self == v.as_str()
    }
}
impl PartialEq<bool> for Value {
    fn eq(&self, v: &bool) -> bool {
        self.as_bool() == Some(*v)
    }
}
macro_rules! number{
 ($($n:ty),*)=>{$(
 impl PartialEq<$n> for Value{fn eq(&self,v:&$n)->bool{self.as_i64().is_some_and(|i|i as i128==*v as i128)||self.as_u64().is_some_and(|i|i as i128==*v as i128)}}
 impl From<$n> for Value{fn from(v:$n)->Self{Self::Number(v.into())}}
 )*};}
number!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);
macro_rules! reverse{($($n:ty),*)=>{$(impl PartialEq<Value> for $n{fn eq(&self,v:&Value)->bool{v==self}})*};}
reverse!(String, &str, i32, u32, i64, u64, usize, bool);
key!(&&str);
impl PartialEq<bool> for &Value {
    fn eq(&self, v: &bool) -> bool {
        *self == v
    }
}
impl PartialEq<i32> for &Value {
    fn eq(&self, v: &i32) -> bool {
        *self == v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cloned_account_isolation() {
        let source = json!({"deck":[{"name":"original","ids":[1,2]}]});
        let mut copy = source.clone();
        copy["deck"][0]["ids"][1] = json!(3);
        copy["deck"][0].as_object_mut().unwrap().remove("name");
        assert_eq!(source["deck"][0]["name"], "original");
        assert_eq!(source["deck"][0]["ids"][1], 2);
        assert_eq!(copy, json!({"deck":[{"ids":[1,3]}]}));
    }
    #[test]
    fn unordered_equality_preserves_wire_order() {
        let a: Value = from_str(r#"{"b":1,"a":2}"#).unwrap();
        let b: Value = from_str(r#"{"a":2,"b":1}"#).unwrap();
        assert_eq!(a, b);
        assert_eq!(to_string(&a).unwrap(), r#"{"b":1,"a":2}"#);
    }
    #[test]
    fn scalar_boundaries_and_unicode() {
        let v = json!([u64::MAX, i64::MIN, -0.125, null, "sample\n🍏", false]);
        assert_eq!(from_slice::<Value>(&to_vec(&v).unwrap()).unwrap(), v);
        assert_eq!(v[0].as_u64(), Some(u64::MAX));
        assert!(v[99]["missing"].is_null());
    }
}
