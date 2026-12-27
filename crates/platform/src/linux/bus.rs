//! Talking to other programs over D-Bus.
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, MessageIterator};
use zbus::zvariant::{DynamicType, OwnedValue, Value};
use zbus::{MatchRule, Message};

pub type Dict = HashMap<String, OwnedValue>;

/// Nobody may keep us waiting for longer than this.
const PATIENCE: Duration = Duration::from_secs(6);

/// A connection of one's own, for those who listen: a slow listener holds up nobody else.
pub fn new(system: bool) -> Option<Connection> {
    // Each thread of this pool looks around twice a second for ever. It is needed only for a moment while a connection is
    // made, and one thread is enough for that.
    static FEW: std::sync::Once = std::sync::Once::new();
    FEW.call_once(|| blocking::set_max_blocking_threads(std::num::NonZeroUsize::MIN));
    let b = if system { Builder::system() } else { Builder::session() };
    b.ok()?.method_timeout(PATIENCE).build().ok()
}
pub fn session() -> Option<&'static Connection> {
    static C: OnceLock<Option<Connection>> = OnceLock::new();
    C.get_or_init(|| new(false)).as_ref()
}
pub fn system() -> Option<&'static Connection> {
    static C: OnceLock<Option<Connection>> = OnceLock::new();
    C.get_or_init(|| new(true)).as_ref()
}

/// Something that can be asked things.
#[derive(Clone)]
pub struct Peer {
    pub conn: &'static Connection,
    pub name: String,
    pub path: String,
    pub iface: String,
}
impl Peer {
    pub fn session(name: &str, path: &str, iface: &str) -> Option<Peer> {
        Some(Peer { conn: session()?, name: name.into(), path: path.into(), iface: iface.into() })
    }
    pub fn system(name: &str, path: &str, iface: &str) -> Option<Peer> {
        Some(Peer { conn: system()?, name: name.into(), path: path.into(), iface: iface.into() })
    }
    pub fn at(&self, path: &str, iface: &str) -> Peer {
        Peer { path: path.into(), iface: iface.into(), ..self.clone() }
    }
    pub fn ask<B: serde::Serialize + DynamicType>(&self, method: &str, body: &B) -> zbus::Result<Message> {
        self.conn.call_method(Some(self.name.as_str()), self.path.as_str(), Some(self.iface.as_str()), method, body)
    }
    /// The answer to a question; nothing if it makes no sense.
    pub fn get<B, T>(&self, method: &str, body: &B) -> Option<T>
    where
        B: serde::Serialize + DynamicType,
        T: serde::de::DeserializeOwned + zbus::zvariant::Type,
    {
        self.ask(method, body).ok()?.body().deserialize().ok()
    }
    /// All properties of its interface.
    pub fn all(&self) -> Dict {
        self.at(&self.path, "org.freedesktop.DBus.Properties").get("GetAll", &(self.iface.as_str(),)).unwrap_or_default()
    }
    pub fn prop(&self, name: &str) -> Option<OwnedValue> {
        self.at(&self.path, "org.freedesktop.DBus.Properties").get("Get", &(self.iface.as_str(), name))
    }
    pub fn set(&self, name: &str, v: Value) -> bool {
        self.at(&self.path, "org.freedesktop.DBus.Properties").ask("Set", &(self.iface.as_str(), name, v)).is_ok()
    }
}

/// Is somebody there by this name?
pub fn there(conn: &'static Connection, name: &str) -> bool {
    let bus = Peer { conn, name: "org.freedesktop.DBus".into(), path: "/org/freedesktop/DBus".into(), iface: "org.freedesktop.DBus".into() };
    bus.get("NameHasOwner", &(name,)).unwrap_or(false)
}
pub fn names(conn: &'static Connection) -> Vec<String> {
    let bus = Peer { conn, name: "org.freedesktop.DBus".into(), path: "/org/freedesktop/DBus".into(), iface: "org.freedesktop.DBus".into() };
    bus.get("ListNames", &()).unwrap_or_default()
}
/// The process behind a name.
pub fn pid(conn: &'static Connection, name: &str) -> u32 {
    let bus = Peer { conn, name: "org.freedesktop.DBus".into(), path: "/org/freedesktop/DBus".into(), iface: "org.freedesktop.DBus".into() };
    bus.get("GetConnectionUnixProcessID", &(name,)).unwrap_or(0)
}

/// Calls `f` for every signal that fits, on a thread of its own. The rule is one of D-Bus:
/// `type='signal',interface='…'`. `f` ends it by returning `false`.
pub fn on(system: bool, rule: &str, mut f: impl FnMut(Message) -> bool + Send + 'static) {
    let rule = rule.to_string();
    crate::util::thread("bus", move || {
        let Some(c) = new(system) else { return };
        let Ok(rule) = MatchRule::try_from(rule.as_str()) else { return };
        let Ok(all) = MessageIterator::for_match_rule(rule.to_owned(), &c, Some(256)) else { return };
        for m in all.flatten() {
            if !f(m) {
                return;
            }
        }
    });
}

// Values out of dictionaries.

pub fn text(d: &Dict, k: &str) -> String {
    d.get(k).and_then(|v| string(v)).unwrap_or_default()
}
/// Text, or the path of an object.
pub fn string(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        Value::Value(v) => string(v),
        _ => None,
    }
}
pub fn number(v: &Value) -> Option<f64> {
    Some(match v {
        Value::U8(n) => *n as f64,
        Value::Bool(b) => *b as u8 as f64,
        Value::I16(n) => *n as f64,
        Value::U16(n) => *n as f64,
        Value::I32(n) => *n as f64,
        Value::U32(n) => *n as f64,
        Value::I64(n) => *n as f64,
        Value::U64(n) => *n as f64,
        Value::F64(n) => *n,
        Value::Value(v) => return number(v),
        _ => return None,
    })
}
pub fn num(d: &Dict, k: &str) -> Option<f64> {
    d.get(k).and_then(|v| number(v))
}
pub fn flag(d: &Dict, k: &str) -> bool {
    num(d, k).is_some_and(|n| n != 0.0)
}
pub fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().filter_map(string).collect(),
        Value::Value(v) => strings(v),
        _ => vec![],
    }
}
