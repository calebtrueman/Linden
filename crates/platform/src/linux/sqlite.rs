//! Reading databases other programs keep, with the SQLite of the system. Looked up when it is needed,
//! so that nothing is missing where there is none.
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

struct Lib {
    open: unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int,
    close: unsafe extern "C" fn(*mut c_void) -> c_int,
    prepare: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int,
    bind: unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int,
    step: unsafe extern "C" fn(*mut c_void) -> c_int,
    count: unsafe extern "C" fn(*mut c_void) -> c_int,
    blob: unsafe extern "C" fn(*mut c_void, c_int) -> *const c_void,
    bytes: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    finalize: unsafe extern "C" fn(*mut c_void) -> c_int,
}
fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let h = libc::dlopen(c"libsqlite3.so.0".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
        if h.is_null() {
            return None;
        }
        // SAFETY: the types are those of sqlite3.h, which have not changed in twenty years.
        macro_rules! f {
            ($name:literal, $t:ty) => {{
                let p = libc::dlsym(h, $name.as_ptr());
                if p.is_null() {
                    return None;
                }
                std::mem::transmute::<*mut c_void, $t>(p)
            }};
        }
        Some(Lib {
            open: f!(c"sqlite3_open_v2", unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int),
            close: f!(c"sqlite3_close", unsafe extern "C" fn(*mut c_void) -> c_int),
            prepare: f!(c"sqlite3_prepare_v2", unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int),
            bind: f!(c"sqlite3_bind_int64", unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int),
            step: f!(c"sqlite3_step", unsafe extern "C" fn(*mut c_void) -> c_int),
            count: f!(c"sqlite3_column_count", unsafe extern "C" fn(*mut c_void) -> c_int),
            blob: f!(c"sqlite3_column_blob", unsafe extern "C" fn(*mut c_void, c_int) -> *const c_void),
            bytes: f!(c"sqlite3_column_bytes", unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
            finalize: f!(c"sqlite3_finalize", unsafe extern "C" fn(*mut c_void) -> c_int),
        })
    })
    .as_ref()
}
const READONLY: c_int = 1;
const ROW: c_int = 100;
const DONE: c_int = 101;

/// Open only as long as it is needed: a program may want to replace its file.
pub struct Db(*mut c_void, &'static Lib);

impl Db {
    pub fn open(path: &Path) -> Option<Db> {
        let path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
        // It has to be closed even when opening it failed.
        let mut db = Db(null_mut(), lib()?);
        let ok = unsafe { (db.1.open)(path.as_ptr(), &mut db.0, READONLY, null()) } == 0;
        ok.then_some(db)
    }
    /// Every value as text, nothing as an empty one. `arg` stands for `?1`. `None` when the
    /// question makes no sense there, for example after an update of that program.
    pub fn rows(&self, sql: &CStr, arg: i64) -> Option<Vec<Vec<String>>> {
        let mut st = null_mut();
        let mut out = vec![];
        unsafe {
            if (self.1.prepare)(self.0, sql.as_ptr(), -1, &mut st, null_mut()) != 0 {
                return None;
            }
            // Refused when there is no `?1`, which is fine.
            (self.1.bind)(st, 1, arg);
            let end = loop {
                match (self.1.step)(st) {
                    ROW => out.push((0..(self.1.count)(st)).map(|i| self.text(st, i)).collect()),
                    end => break end,
                }
            };
            (self.1.finalize)(st);
            (end == DONE).then_some(out)
        }
    }
    unsafe fn text(&self, st: *mut c_void, i: c_int) -> String {
        let (p, n) = unsafe { ((self.1.blob)(st, i) as *const u8, (self.1.bytes)(st, i)) };
        if p.is_null() || n <= 0 {
            return String::new();
        }
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n as usize) }).into_owned()
    }
}
impl Drop for Db {
    fn drop(&mut self) {
        unsafe { (self.1.close)(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn values_come_as_text() {
        if lib().is_none() {
            return;
        }
        let db = Db::open(Path::new(":memory:")).unwrap();
        assert_eq!(db.rows(c"SELECT 'zażółć', ?1 + 1, NULL UNION ALL SELECT x'41', 2.5, ''", 41).unwrap(), [["zażółć", "42", ""], ["A", "2.5", ""]]);
        assert!(db.rows(c"SELECT x FROM nothing", 0).is_none());
        assert!(Db::open(Path::new("/no/such.db")).is_none());
    }
}
