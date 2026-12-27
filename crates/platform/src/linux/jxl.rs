//! JPEG XL with the library of the system, when there is one: Fedora and Gnome ship their wallpapers this way, and
//! it reads them several times faster than what we bring along. All that is used of it has been the same since 0.7.
use crate::image::from_rgba;
use crate::pixels::Pixels;
use crate::reduce::Sums;
use std::ffi::{c_int, c_void, CStr};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Condvar, Mutex, OnceLock};

type Dec = *mut c_void;
type Runner = unsafe extern "C" fn();
#[repr(C)]
struct Format {
    channels: u32,
    kind: c_int,
    endian: c_int,
    align: usize,
}
struct Lib {
    create: unsafe extern "C" fn(*const Memory) -> Dec,
    destroy: unsafe extern "C" fn(Dec),
    subscribe: unsafe extern "C" fn(Dec, c_int) -> c_int,
    input: unsafe extern "C" fn(Dec, *const u8, usize) -> c_int,
    close: unsafe extern "C" fn(Dec),
    process: unsafe extern "C" fn(Dec) -> c_int,
    info: unsafe extern "C" fn(Dec, *mut u32) -> c_int,
    size: unsafe extern "C" fn(Dec, *const Format, *mut usize) -> c_int,
    output: unsafe extern "C" fn(Dec, *const Format, *mut c_void, usize) -> c_int,
    lines: unsafe extern "C" fn(Dec, *const Format, Lines, *mut c_void) -> c_int,
    threads: Option<Threads>,
}
/// Gets a piece of a line: whose it is, x, y, how many points, and those.
type Lines = unsafe extern "C" fn(*mut c_void, usize, usize, usize, *const c_void);
unsafe extern "C" fn line(sums: *mut c_void, x: usize, y: usize, n: usize, px: *const c_void) {
    let (sums, px) = unsafe { (&*sums.cast::<Sums>(), std::slice::from_raw_parts(px.cast::<u8>(), n * 4)) };
    sums.add::<4>(x, y, px);
}
struct Threads {
    create: unsafe extern "C" fn(*const c_void, usize) -> *mut c_void,
    destroy: unsafe extern "C" fn(*mut c_void),
    run: Runner,
    set: unsafe extern "C" fn(Dec, Runner, *mut c_void) -> c_int,
}
const BASIC_INFO: c_int = 0x40;
const FULL_IMAGE: c_int = 0x1000;
const NEED_OUTPUT: c_int = 5;
const UINT8: c_int = 2;

/// Where the library gets its memory from. Most wallpapers are read piece by piece and need 50 MB. Others are laid out as a whole
/// and take up to a gigabyte, which shows when they ask for a surface of the full size: of those only one is read at a time.
#[repr(C)]
struct Memory {
    big: *const AtomicBool,
    alloc: unsafe extern "C" fn(*const AtomicBool, usize) -> *mut c_void,
    free: unsafe extern "C" fn(*const AtomicBool, *mut c_void),
}
const BIG: usize = 60 << 20;
static ONE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
unsafe extern "C" fn alloc(big: *const AtomicBool, n: usize) -> *mut c_void {
    if n >= BIG && !unsafe { &*big }.swap(true, SeqCst) {
        let mut taken = ONE.0.lock().unwrap_or_else(|e| e.into_inner());
        while *taken {
            taken = ONE.1.wait(taken).unwrap_or_else(|e| e.into_inner());
        }
        *taken = true;
    }
    unsafe { libc::malloc(n) }
}
unsafe extern "C" fn free(_: *const AtomicBool, p: *mut c_void) {
    unsafe { libc::free(p) }
}

fn open(names: &[&CStr]) -> Option<*mut c_void> {
    names.iter().map(|n| unsafe { libc::dlopen(n.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }).find(|h| !h.is_null())
}
macro_rules! get {
    ($lib:expr, $name:expr) => {{
        let p = unsafe { libc::dlsym($lib, $name.as_ptr()) };
        if p.is_null() {
            return None;
        }
        // The types are those of the header of the library.
        unsafe { std::mem::transmute_copy::<*mut c_void, _>(&p) }
    }};
}
fn threads(l: *mut c_void) -> Option<Threads> {
    let t = open(&[c"libjxl_threads.so.0.12", c"libjxl_threads.so.0.11", c"libjxl_threads.so.0.10", c"libjxl_threads.so.0.9", c"libjxl_threads.so.0.8", c"libjxl_threads.so.0.7"])?;
    Some(Threads {
        create: get!(t, c"JxlThreadParallelRunnerCreate"),
        destroy: get!(t, c"JxlThreadParallelRunnerDestroy"),
        run: get!(t, c"JxlThreadParallelRunner"),
        set: get!(l, c"JxlDecoderSetParallelRunner"),
    })
}
fn load() -> Option<Lib> {
    let l = open(&[c"libjxl.so.0.12", c"libjxl.so.0.11", c"libjxl.so.0.10", c"libjxl.so.0.9", c"libjxl.so.0.8", c"libjxl.so.0.7"])?;
    Some(Lib {
        create: get!(l, c"JxlDecoderCreate"),
        destroy: get!(l, c"JxlDecoderDestroy"),
        subscribe: get!(l, c"JxlDecoderSubscribeEvents"),
        input: get!(l, c"JxlDecoderSetInput"),
        close: get!(l, c"JxlDecoderCloseInput"),
        process: get!(l, c"JxlDecoderProcessInput"),
        info: get!(l, c"JxlDecoderGetBasicInfo"),
        size: get!(l, c"JxlDecoderImageOutBufferSize"),
        output: get!(l, c"JxlDecoderSetImageOutBuffer"),
        lines: get!(l, c"JxlDecoderSetImageOutCallback"),
        threads: threads(l),
    })
}

/// `None` when there is no such library, or it cannot read the picture. `cores`: how many may work on it. `by`: how many points
/// of a picture of this size become one.
pub(crate) fn read(bytes: &[u8], cores: usize, by: &dyn Fn(u32, u32) -> u32) -> Option<Pixels> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    let l = LIB.get_or_init(load).as_ref()?;
    let big = AtomicBool::new(false);
    // The library makes a copy of this, but not of what it points to.
    let dec = unsafe { (l.create)(&Memory { big: &big, alloc, free }) };
    if dec.is_null() {
        return None;
    }
    let team = l.threads.as_ref().filter(|_| cores > 1).map(|t| (t, unsafe { (t.create)(std::ptr::null(), cores) })).filter(|t| !t.1.is_null());
    if let Some((t, r)) = &team {
        unsafe { (t.set)(dec, t.run, *r) };
    }
    let p = unsafe { decode(l, dec, bytes, by) };
    unsafe { (l.destroy)(dec) };
    if let Some((t, r)) = team {
        unsafe { (t.destroy)(r) };
    }
    if big.load(SeqCst) {
        *ONE.0.lock().unwrap_or_else(|e| e.into_inner()) = false;
        ONE.1.notify_one();
    }
    p
}
/// # Safety
/// `dec` is a new decoder of `l`.
unsafe fn decode(l: &Lib, dec: Dec, bytes: &[u8], by: &dyn Fn(u32, u32) -> u32) -> Option<Pixels> {
    let f = Format { channels: 4, kind: UINT8, endian: 0, align: 0 };
    let (mut w, mut h, mut v) = (0u32, 0u32, Vec::<u8>::new());
    // In a box, so that it stays where the library was told it is.
    let mut sums: Option<Box<Sums>> = None;
    unsafe {
        if (l.subscribe)(dec, BASIC_INFO | FULL_IMAGE) != 0 || (l.input)(dec, bytes.as_ptr(), bytes.len()) != 0 {
            return None;
        }
        (l.close)(dec);
        loop {
            match (l.process)(dec) {
                BASIC_INFO => {
                    // Far more than the 204 bytes it has. The size comes after one other number.
                    let mut info = [0u32; 256];
                    if (l.info)(dec, info.as_mut_ptr()) != 0 {
                        return None;
                    }
                    (w, h) = (info[1], info[2]);
                    sums = Sums::new(w, h, by(w, h)).map(Box::new);
                }
                NEED_OUTPUT if sums.is_some() => {
                    let to = sums.as_deref().map_or(std::ptr::null(), |s| s as *const Sums);
                    if (l.lines)(dec, &f, line, to as *mut c_void) != 0 {
                        return None;
                    }
                }
                NEED_OUTPUT => {
                    let mut n = 0usize;
                    if (l.size)(dec, &f, &mut n) != 0 || n != w as usize * h as usize * 4 || n > 1 << 30 {
                        return None;
                    }
                    v = vec![0; n];
                    if (l.output)(dec, &f, v.as_mut_ptr().cast(), n) != 0 {
                        return None;
                    }
                }
                // The first picture of those that move is enough.
                FULL_IMAGE => return Some(sums.map_or_else(|| from_rgba(w, h, v), |s| s.done())),
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn nonsense_is_refused() {
        assert!(super::read(b"\xff\x0anonsense", 2, &|_, _| 1).is_none());
        assert!(super::read(&[], 1, &|_, _| 1).is_none());
    }
}
