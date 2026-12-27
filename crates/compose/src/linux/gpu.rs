//! Paints what `smooth-scene` has found out is to be seen with the graphics card, through EGL and OpenGL ES 3. Both
//! are looked for when the program runs. Where they are missing, the processor paints as before.
use smooth_scene::{Affine, IRect, Item, Lut, Paint, Round, Stage, Surface};
use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::rc::Rc;

type Ptr = *mut c_void;
type Result<T> = std::result::Result<T, String>;

macro_rules! functions {
    ($name:ident { $($f:ident($($t:ty),*) $(-> $r:ty)?;)* }) => {
        #[allow(non_snake_case)]
        struct $name { $($f: unsafe extern "C" fn($($t),*) $(-> $r)?,)* }
        impl $name {
            /// # Safety
            /// `find` must give functions of these kinds.
            unsafe fn load(find: impl Fn(&CStr) -> Ptr) -> Result<$name> {
                Ok($name { $($f: {
                    let p = find(&CString::new(stringify!($f)).unwrap());
                    if p.is_null() {
                        return Err(concat!("no ", stringify!($f)).into());
                    }
                    std::mem::transmute::<Ptr, unsafe extern "C" fn($($t),*) $(-> $r)?>(p)
                },)* })
            }
        }
    };
}
functions!(Egl {
    eglGetPlatformDisplay(c_uint, Ptr, *const isize) -> Ptr;
    eglInitialize(Ptr, *mut c_int, *mut c_int) -> c_uint;
    eglTerminate(Ptr) -> c_uint;
    eglBindAPI(c_uint) -> c_uint;
    eglQueryString(Ptr, c_int) -> *const c_char;
    eglChooseConfig(Ptr, *const c_int, *mut Ptr, c_int, *mut c_int) -> c_uint;
    eglCreateContext(Ptr, Ptr, Ptr, *const c_int) -> Ptr;
    eglDestroyContext(Ptr, Ptr) -> c_uint;
    eglCreatePlatformWindowSurface(Ptr, Ptr, Ptr, *const isize) -> Ptr;
    eglDestroySurface(Ptr, Ptr) -> c_uint;
    eglMakeCurrent(Ptr, Ptr, Ptr, Ptr) -> c_uint;
    eglSwapInterval(Ptr, c_int) -> c_uint;
    eglSwapBuffers(Ptr, Ptr) -> c_uint;
    eglQuerySurface(Ptr, Ptr, c_int, *mut c_int) -> c_uint;
});
functions!(Gl {
    glGetString(c_uint) -> *const c_char;
    glGetError() -> c_uint;
    glCreateShader(c_uint) -> c_uint;
    glShaderSource(c_uint, c_int, *const *const c_char, *const c_int);
    glCompileShader(c_uint);
    glGetShaderiv(c_uint, c_uint, *mut c_int);
    glGetShaderInfoLog(c_uint, c_int, *mut c_int, *mut c_char);
    glCreateProgram() -> c_uint;
    glAttachShader(c_uint, c_uint);
    glLinkProgram(c_uint);
    glGetProgramiv(c_uint, c_uint, *mut c_int);
    glUseProgram(c_uint);
    glGetUniformLocation(c_uint, *const c_char) -> c_int;
    glUniform1i(c_int, c_int);
    glUniform1f(c_int, f32);
    glUniform2f(c_int, f32, f32);
    glUniform4fv(c_int, c_int, *const f32);
    glUniform2fv(c_int, c_int, *const f32);
    glUniformMatrix3x2fv(c_int, c_int, u8, *const f32);
    glGenTextures(c_int, *mut c_uint);
    glDeleteTextures(c_int, *const c_uint);
    glBindTexture(c_uint, c_uint);
    glActiveTexture(c_uint);
    glTexParameteri(c_uint, c_uint, c_int);
    glTexImage2D(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    glTexSubImage2D(c_uint, c_int, c_int, c_int, c_int, c_int, c_uint, c_uint, *const c_void);
    glCopyTexImage2D(c_uint, c_int, c_uint, c_int, c_int, c_int, c_int, c_int);
    glGenerateMipmap(c_uint);
    glGenFramebuffers(c_int, *mut c_uint);
    glBindFramebuffer(c_uint, c_uint);
    glFramebufferTexture2D(c_uint, c_uint, c_uint, c_uint, c_int);
    glViewport(c_int, c_int, c_int, c_int);
    glScissor(c_int, c_int, c_int, c_int);
    glEnable(c_uint);
    glDisable(c_uint);
    glBlendFunc(c_uint, c_uint);
    glClearColor(f32, f32, f32, f32);
    glClear(c_uint);
    glDrawArrays(c_uint, c_int, c_int);
    glReadPixels(c_int, c_int, c_int, c_int, c_uint, c_uint, *mut c_void);
});
const TEXTURE: c_uint = 0x0DE1;
const RGBA: c_uint = 0x1908;
const BYTES: c_uint = 0x1401;
const FRAMEBUFFER: c_uint = 0x8D40;
const BLEND: c_uint = 0x0BE2;
const SCISSOR: c_uint = 0x0C11;
const ZERO: c_uint = 0;
const ONE: c_uint = 1;
const ONE_MINUS_ALPHA: c_uint = 0x0303;

type Swap = unsafe extern "C" fn(Ptr, Ptr, *const c_int, c_int) -> c_uint;
type Make = unsafe extern "C" fn(Ptr, c_int, c_int) -> Ptr;
type Unmake = unsafe extern "C" fn(Ptr);
type Resize = unsafe extern "C" fn(Ptr, c_int, c_int, c_int, c_int);

/// More cuts than this do not happen; a thing with more of them is left to the last ones.
const CUTS: usize = 12;
const CORNERS: &str = "#version 300 es
uniform vec4 box; uniform vec2 screen;
void main() {
    vec2 p = mix(box.xy, box.zw, vec2(gl_VertexID & 1, gl_VertexID >> 1));
    gl_Position = vec4(p.x / screen.x * 2.0 - 1.0, 1.0 - p.y / screen.y * 2.0, 0.0, 1.0);
}";
/// The same sums as in `stage.rs` and `pixels.rs`, so that both ways of painting look alike.
const COLOURS: &str = "#version 300 es
precision highp float; precision highp int;
uniform vec2 screen; uniform float opacity;
uniform int kind[2]; uniform vec4 v[2]; uniform mat3x2 m[2]; uniform vec2 size[2]; uniform float level[2];
uniform sampler2D ta; uniform sampler2D tb;
uniform int cuts; uniform vec4 cut[12]; uniform vec2 how[12];
out vec4 colour;
vec4 get(int i, vec2 at, float l) { return i == 0 ? textureLod(ta, at, l) : textureLod(tb, at, l); }
float side(float p, float len, float n, float inset) {
    float t = min(min(p, len - p), inset + 0.5);
    return p <= len / 2.0 ? t : n - t;
}
vec4 paint(int i, vec2 p) {
    if (kind[i] == 0) return v[i];
    if (kind[i] == 1) return get(i, vec2((clamp(dot(v[i].xyz, vec3(p, 1.0)), 0.0, 1.0) * 255.0 + 0.5) / 256.0, 0.5), 0.0);
    vec2 q = m[i] * vec3(p, 1.0);
    if (kind[i] == 2) return get(i, vec2((clamp(length(q), 0.0, 1.0) * 255.0 + 0.5) / 256.0, 0.5), 0.0);
    if (kind[i] == 4) return get(i, vec2(side(q.x, v[i].x, size[i].x, v[i].z), side(q.y, v[i].y, size[i].y, v[i].z)) / size[i], 0.0);
    if (kind[i] == 5) return get(i, (gl_FragCoord.xy - v[i].xy) / size[i], 0.0);
    float k = exp2(-level[i]);
    vec2 edge = clamp(q * k + 0.5, 0.0, 1.0) * clamp((size[i] - q) * k + 0.5, 0.0, 1.0);
    return get(i, q / size[i], level[i]) * edge.x * edge.y;
}
float cover(vec4 b, float r, vec2 p) {
    if (r <= 0.01) {
        vec2 part = clamp(min(p + 0.5, b.zw) - max(p - 0.5, b.xy), 0.0, 1.0);
        return part.x * part.y;
    }
    vec2 half_ = (b.zw - b.xy) / 2.0;
    r = min(r, min(half_.x, half_.y));
    vec2 q = abs(p - b.xy - half_) - half_ + r;
    return clamp(0.5 - (length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r), 0.0, 1.0);
}
void main() {
    vec2 p = vec2(gl_FragCoord.x, screen.y - gl_FragCoord.y);
    float a = opacity;
    for (int i = 0; i < cuts; i++) {
        float c = cover(cut[i], how[i].x, p);
        a *= how[i].y > 0.5 ? 1.0 - c : c;
    }
    if (a <= 0.0) discard;
    vec4 c = paint(0, p);
    if (kind[1] >= 0) c *= paint(1, p).a;
    colour = c * a;
}";
const SOFT: &str = "#version 300 es
precision highp float;
uniform sampler2D ta; uniform vec2 screen; uniform vec2 way; uniform float sigma; uniform float level;
out vec4 colour;
void main() {
    vec2 at = gl_FragCoord.xy / screen;
    vec4 sum = vec4(0.0); float all = 0.0;
    int n = int(min(ceil(sigma * 2.5), 40.0));
    for (int i = -n; i <= n; i++) {
        float w = exp(-float(i * i) / (2.0 * sigma * sigma));
        sum += textureLod(ta, at + way * float(i), level) * w; all += w;
    }
    colour = sum / all;
}";

/// The numbers the programs are given, and where each is in the list below. They are asked for some thousand times for a
/// picture, too often to look for them by name.
const NAMES: [&CStr; 15] = [c"box", c"screen", c"opacity", c"kind", c"v", c"m", c"size", c"level", c"ta", c"tb", c"cuts", c"cut", c"how", c"way", c"sigma"];
const BOX: usize = 0;
const SCREEN: usize = 1;
const OPACITY: usize = 2;
const KIND: usize = 3;
const V: usize = 4;
const M: usize = 5;
const SIZE: usize = 6;
const LEVEL: usize = 7;
const TA: usize = 8;
const TB: usize = 9;
const CUTS_N: usize = 10;
const CUT: usize = 11;
const HOW: usize = 12;
const WAY: usize = 13;
const SIGMA: usize = 14;

struct Program {
    id: c_uint,
    /// Those of the other program are not found, and OpenGL passes over them.
    at: [c_int; NAMES.len()],
}
struct Texture {
    id: c_uint,
    version: u64,
    size: (u32, u32),
    small: bool,
    used: u64,
}

pub struct Gpu {
    egl: Egl,
    gl: Gl,
    display: Ptr,
    config: Ptr,
    context: Ptr,
    swap: Option<Swap>,
    /// The memory of a window says how many pictures ago it was shown.
    ages: bool,
    window: Option<(Make, Unmake, Resize)>,
    colours: Program,
    soft: Program,
    /// By the address of the surface; the version tells whether it is still the same one.
    pictures: HashMap<usize, Texture>,
    ramps: HashMap<u64, Texture>,
    /// The screen below frosted glass, and that made soft.
    below: [c_uint; 3],
    frame: c_uint,
    turn: u64,
}

/// What is painted on. It must go before the surface of Wayland that it was made for.
pub struct Window {
    native: Ptr,
    surface: Ptr,
    display: Ptr,
    size: (i32, i32),
    /// What changed with the last pictures, the newest first.
    before: VecDeque<Vec<IRect>>,
    unmake: Unmake,
    destroy: unsafe extern "C" fn(Ptr, Ptr) -> c_uint,
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)(self.display, self.surface);
            (self.unmake)(self.native);
        }
    }
}

unsafe fn open(name: &CStr) -> Result<Ptr> {
    let p = libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
    if p.is_null() {
        return Err(format!("no {}", name.to_string_lossy()));
    }
    Ok(p)
}
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

impl Gpu {
    /// # Safety
    /// `display` is a living `wl_display` that lives longer than this.
    pub unsafe fn wayland(display: Ptr) -> Result<Gpu> {
        Gpu::new(0x31D8, display, 4)
    }
    /// Without any window, for tests.
    pub fn alone() -> Result<Gpu> {
        unsafe { Gpu::new(0x31DD, std::ptr::null_mut(), 0) }
    }
    unsafe fn new(platform: c_uint, native: Ptr, kind: c_int) -> Result<Gpu> {
        let lib = open(c"libEGL.so.1")?;
        let egl = Egl::load(|n| libc::dlsym(lib, n.as_ptr()))?;
        let find = libc::dlsym(lib, c"eglGetProcAddress".as_ptr());
        if find.is_null() {
            return Err("no eglGetProcAddress".into());
        }
        let find: unsafe extern "C" fn(*const c_char) -> Ptr = std::mem::transmute(find);
        let window = if native.is_null() {
            None
        } else {
            let lib = open(c"libwayland-egl.so.1")?;
            let f = [c"wl_egl_window_create", c"wl_egl_window_destroy", c"wl_egl_window_resize"].map(|n| libc::dlsym(lib, n.as_ptr()));
            if f.iter().any(|f| f.is_null()) {
                return Err("libwayland-egl is not complete".into());
            }
            Some((std::mem::transmute::<Ptr, Make>(f[0]), std::mem::transmute::<Ptr, Unmake>(f[1]), std::mem::transmute::<Ptr, Resize>(f[2])))
        };
        let display = (egl.eglGetPlatformDisplay)(platform, native, std::ptr::null());
        if display.is_null() || (egl.eglInitialize)(display, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            return Err("EGL does not start".into());
        }
        // Everything from here on is undone by the end of the display.
        let end = |why: String| {
            (egl.eglTerminate)(display);
            why
        };
        let mut config = std::ptr::null_mut();
        let mut n = 0;
        // Eight bits for each colour and for how much is seen through; OpenGL ES 3; for windows or for none.
        let want = [0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3021, 8, 0x3040, 0x40, 0x3033, kind, 0x3038];
        (egl.eglBindAPI)(0x30A0);
        if (egl.eglChooseConfig)(display, want.as_ptr(), &mut config, 1, &mut n) == 0 || n == 0 {
            return Err(end("no fitting kind of picture".into()));
        }
        let context = (egl.eglCreateContext)(display, config, std::ptr::null_mut(), [0x3098, 3, 0x3038].as_ptr());
        if context.is_null() || (egl.eglMakeCurrent)(display, std::ptr::null_mut(), std::ptr::null_mut(), context) == 0 {
            return Err(end("no OpenGL ES 3".into()));
        }
        let gl = Gl::load(|n| find(n.as_ptr())).map_err(end)?;
        let name = text((gl.glGetString)(0x1F01));
        // The processor in disguise. We are faster than that.
        if !native.is_null() && ["llvmpipe", "softpipe", "swrast"].iter().any(|s| name.contains(s)) {
            return Err(end(format!("no graphics card, only {name}")));
        }
        let ext = text((egl.eglQueryString)(display, 0x3055));
        let swap = [("EGL_KHR_swap_buffers_with_damage", c"eglSwapBuffersWithDamageKHR"), ("EGL_EXT_swap_buffers_with_damage", c"eglSwapBuffersWithDamageEXT")];
        let swap = swap.iter().filter(|s| ext.contains(s.0)).map(|s| find(s.1.as_ptr())).find(|p| !p.is_null());
        let colours = program(&gl, COLOURS).map_err(end)?;
        let soft = program(&gl, SOFT).map_err(end)?;
        let (mut below, mut frame) = ([0; 3], 0);
        (gl.glGenTextures)(3, below.as_mut_ptr());
        (gl.glGenFramebuffers)(1, &mut frame);
        Ok(Gpu {
            swap: swap.map(|p| std::mem::transmute::<Ptr, Swap>(p)),
            ages: ext.contains("EGL_EXT_buffer_age"),
            egl,
            gl,
            display,
            config,
            context,
            window,
            colours,
            soft,
            pictures: HashMap::new(),
            ramps: HashMap::new(),
            below,
            frame,
            turn: 0,
        })
    }
    pub fn name(&self) -> String {
        unsafe { text((self.gl.glGetString)(0x1F01)) }
    }
    /// # Safety
    /// `surface` is a living `wl_surface` of the display this was made for, and lives longer than the window.
    pub unsafe fn window(&self, surface: Ptr, w: i32, h: i32) -> Result<Window> {
        let (make, unmake, _) = self.window.ok_or("made without windows")?;
        let native = make(surface, w, h);
        if native.is_null() {
            return Err("no window for EGL".into());
        }
        let s = (self.egl.eglCreatePlatformWindowSurface)(self.display, self.config, native, std::ptr::null());
        if s.is_null() {
            unmake(native);
            return Err("no surface for EGL".into());
        }
        Ok(Window { native, surface: s, display: self.display, size: (w, h), before: VecDeque::new(), unmake, destroy: self.egl.eglDestroySurface })
    }
    /// Paint what has changed and hand it to the compositor, which commits the surface. After an error all of this is
    /// of no use any more.
    pub fn show(&mut self, win: &mut Window, stage: &Stage, (w, h): (i32, i32), damage: &[IRect]) -> Result<()> {
        unsafe {
            if (self.egl.eglMakeCurrent)(self.display, win.surface, win.surface, self.context) == 0 {
                return Err("the graphics card is gone".into());
            }
            if win.size != (w, h) {
                if let Some((.., resize)) = self.window {
                    resize(win.native, w, h, 0, 0);
                }
                win.size = (w, h);
                win.before.clear();
            }
            // The compositor says itself when it wants the next picture.
            (self.egl.eglSwapInterval)(self.display, 0);
            let mut age = 0;
            if self.ages {
                (self.egl.eglQuerySurface)(self.display, win.surface, 0x313D, &mut age);
            }
            let whole = [IRect::new(0, 0, w, h)];
            let mut parts = damage.to_vec();
            match age as usize {
                n if n > 0 && n - 1 <= win.before.len() => win.before.iter().take(n - 1).flatten().for_each(|r| add(&mut parts, *r)),
                _ => parts = whole.to_vec(),
            }
            (self.gl.glBindFramebuffer)(FRAMEBUFFER, 0);
            stage.items(|items| self.paint(items, &parts, (w, h), 0));
            win.before.push_front(damage.to_vec());
            win.before.truncate(4);
            let boxes: Vec<c_int> = damage.iter().flat_map(|d| [d.x0, h - d.y1, d.x1 - d.x0, d.y1 - d.y0]).collect();
            let ok = match self.swap {
                Some(f) => f(self.display, win.surface, boxes.as_ptr(), damage.len() as c_int),
                None => (self.egl.eglSwapBuffers)(self.display, win.surface),
            };
            if ok == 0 || (self.gl.glGetError)() == 0x0507 {
                return Err("the graphics card is gone".into());
            }
        }
        Ok(())
    }
    /// Paint into memory, to compare it with what the processor paints.
    pub fn picture(&mut self, stage: &Stage, (w, h): (i32, i32), parts: &[IRect], px: Option<&mut [u32]>) -> Result<()> {
        unsafe {
            let gl = &self.gl;
            // Texture and frame are kept in the last places of `below`, which only frosted glass uses otherwise.
            let kept = self.pictures.entry(0).or_insert_with(|| {
                let mut t = Texture { id: 0, version: 0, size: (0, 0), small: false, used: u64::MAX };
                (gl.glGenTextures)(1, &mut t.id);
                t
            });
            let (id, mut frame) = (kept.id, kept.version as c_uint);
            if kept.size != (w as u32, h as u32) {
                (gl.glBindTexture)(TEXTURE, id);
                (gl.glTexImage2D)(TEXTURE, 0, 0x8058, w, h, 0, RGBA, BYTES, std::ptr::null());
                (gl.glGenFramebuffers)(1, &mut frame);
                (gl.glBindFramebuffer)(FRAMEBUFFER, frame);
                (gl.glFramebufferTexture2D)(FRAMEBUFFER, 0x8CE0, TEXTURE, id, 0);
                (kept.size, kept.version) = ((w as u32, h as u32), frame as u64);
            }
            (gl.glBindFramebuffer)(FRAMEBUFFER, frame);
            stage.items(|items| self.paint(items, parts, (w, h), frame));
            let mut one = [0u32];
            // Reading waits until everything is painted.
            (self.gl.glReadPixels)(0, 0, 1, 1, RGBA, BYTES, one.as_mut_ptr() as _);
            if let Some(px) = px {
                assert_eq!(px.len(), (w * h) as usize);
                let mut read = vec![0u32; px.len()];
                (self.gl.glReadPixels)(0, 0, w, h, RGBA, BYTES, read.as_mut_ptr() as _);
                for (to, from) in px.chunks_mut(w as usize).zip(read.chunks(w as usize).rev()) {
                    to.iter_mut().zip(from).for_each(|(t, f)| *t = f & 0xff00ff00 | (f & 255) << 16 | f >> 16 & 255);
                }
            }
            match (self.gl.glGetError)() {
                0 => Ok(()),
                e => Err(format!("OpenGL error {e:#x}")),
            }
        }
    }

    unsafe fn paint(&mut self, items: &[Item], parts: &[IRect], (w, h): (i32, i32), target: c_uint) {
        self.turn += 1;
        (self.gl.glViewport)(0, 0, w, h);
        (self.gl.glEnable)(SCISSOR);
        self.ready((w, h));
        for part in parts.iter().map(|p| p.and(IRect::new(0, 0, w, h))).filter(|p| !p.empty()) {
            (self.gl.glScissor)(part.x0, h - part.y1, part.x1 - part.x0, part.y1 - part.y0);
            (self.gl.glClearColor)(0.0, 0.0, 0.0, 0.0);
            (self.gl.glClear)(0x4000);
            for i in items {
                let area = i.bounds.and(part);
                if !area.empty() {
                    self.item(i, area, (w, h), part, target);
                }
            }
        }
        (self.gl.glDisable)(SCISSOR);
        if self.turn.is_multiple_of(64) {
            let (gl, turn) = (&self.gl, self.turn);
            let old = |t: &mut Texture| {
                let keep = t.used == u64::MAX || t.used + 240 > turn;
                if !keep {
                    (gl.glDeleteTextures)(1, &t.id);
                }
                keep
            };
            self.pictures.retain(|_, t| old(t));
            self.ramps.retain(|_, t| old(t));
        }
    }
    unsafe fn ready(&self, (w, h): (i32, i32)) {
        let (gl, p) = (&self.gl, &self.colours);
        (gl.glUseProgram)(p.id);
        (gl.glUniform2f)(p.at[SCREEN], w as f32, h as f32);
        (gl.glUniform1i)(p.at[TA], 0);
        (gl.glUniform1i)(p.at[TB], 1);
        (gl.glEnable)(BLEND);
        (gl.glBlendFunc)(ONE, ONE_MINUS_ALPHA);
    }
    unsafe fn item(&mut self, i: &Item, area: IRect, screen: (i32, i32), part: IRect, target: c_uint) {
        let hole = [0.0, 0.0, 0.0, 1.0];
        let mut one = Source::default();
        let mut two = Source { kind: -1, ..Source::default() };
        match &i.paint {
            Paint::Hole => one.v = hole,
            Paint::Frost(sigma) => {
                self.frost(i.bounds, *sigma, screen, part, target);
                let b = i.bounds;
                one = Source { kind: 5, v: [b.x0 as f32, (screen.1 - b.y1) as f32, 0.0, 0.0], size: [(b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32], texture: self.below[2], ..one };
            }
            Paint::Mask(m) => {
                one = self.source(&m.0);
                two = self.source(&m.1);
            }
            p => one = self.source(p),
        }
        let (gl, p) = (&self.gl, &self.colours);
        let (a, b) = (&one, &two);
        for (n, s) in [(1, b), (0, a)] {
            (gl.glActiveTexture)(0x84C0 + n);
            (gl.glBindTexture)(TEXTURE, s.texture);
        }
        let cuts = &i.cuts[i.cuts.len().saturating_sub(CUTS)..];
        let boxes: Vec<f32> = cuts.iter().flat_map(|(r, _)| [r.x0, r.y0, r.x1, r.y1]).collect();
        let how: Vec<f32> = cuts.iter().flat_map(|(r, out)| [r.r, *out as u32 as f32]).collect();
        (gl.glUniform1i)(p.at[CUTS_N], cuts.len() as c_int);
        if !cuts.is_empty() {
            (gl.glUniform4fv)(p.at[CUT], cuts.len() as c_int, boxes.as_ptr());
            (gl.glUniform2fv)(p.at[HOW], cuts.len() as c_int, how.as_ptr());
        }
        (gl.glUniform1f)(p.at[OPACITY], i.opacity.min(1.0));
        let send = |a: &Source, b: &Source| {
            // The places of the parts of a list follow each other.
            for (n, s) in [(0, a), (1, b)] {
                (gl.glUniform1i)(p.at[KIND] + n, s.kind);
                (gl.glUniform1f)(p.at[LEVEL] + n, s.level);
                (gl.glUniform4fv)(p.at[V] + n, 1, s.v.as_ptr());
                (gl.glUniform2fv)(p.at[SIZE] + n, 1, s.size.as_ptr());
                (gl.glUniformMatrix3x2fv)(p.at[M] + n, 1, 0, s.m.0.as_ptr());
            }
        };
        let fill = || {
            // Of a frame or a shadow only the rim is worth looking at.
            for r in around(area, cuts) {
                (gl.glUniform4fv)(p.at[BOX], 1, [r.x0, r.y0, r.x1, r.y1].map(|v| v as f32).as_ptr());
                (gl.glDrawArrays)(5, 0, 4);
            }
        };
        if let Paint::Hole | Paint::Frost(_) = i.paint {
            // Take away what is below first.
            (gl.glBlendFunc)(ZERO, ONE_MINUS_ALPHA);
            send(&Source { v: hole, ..Source::default() }, &two);
            fill();
            if let Paint::Frost(_) = i.paint {
                (gl.glBlendFunc)(ONE, ONE);
                send(a, b);
                fill();
            }
            (gl.glBlendFunc)(ONE, ONE_MINUS_ALPHA);
        } else {
            send(a, b);
            fill();
        }
    }
    unsafe fn source(&mut self, p: &Paint) -> Source {
        let none = Source::default();
        match p {
            Paint::Solid(c) => Source { v: [c >> 16 & 255, c >> 8 & 255, c & 255, c >> 24].map(|v| v as f32 / 255.0), ..none },
            Paint::Linear([a, b, c], lut, key) => Source { kind: 1, v: [*a, *b, *c, 0.0], texture: self.ramp(lut, *key), ..none },
            Paint::Radial(m, lut, key) => Source { kind: 2, m: *m, texture: self.ramp(lut, *key), ..none },
            Paint::Picture(m, s) => {
                let mut n = 0;
                while m.step() / (1 << n) as f32 >= 1.9 && n < 6 {
                    n += 1;
                }
                let (w, h) = s.size();
                let n = n.min(w.max(h).max(1).ilog2());
                Source { kind: 3, m: *m, size: [w as f32, h as f32], level: n as f32, texture: self.surface(s, n > 0), ..none }
            }
            Paint::Nine(m, s, w, h, inset) => Source { kind: 4, m: *m, v: [*w, *h, *inset, 0.0], size: [s.size().0 as f32, s.size().1 as f32], texture: self.surface(s, false), ..none },
            // Neither lies within a mask.
            Paint::Mask(m) => self.source(&m.0),
            Paint::Hole | Paint::Frost(_) => none,
        }
    }
    unsafe fn surface(&mut self, s: &Rc<Surface>, small: bool) -> c_uint {
        let (gl, size) = (&self.gl, s.size());
        if size.0 == 0 || size.1 == 0 {
            return 0;
        }
        let t = self.pictures.entry(Rc::as_ptr(s) as usize).or_insert_with(|| Texture { id: texture(gl), version: 0, size: (0, 0), small: false, used: 0 });
        t.used = self.turn;
        (gl.glActiveTexture)(0x84C0);
        if t.version != s.version() {
            upload(gl, t, size, &s.data());
            t.version = s.version();
        }
        if small && !t.small {
            (gl.glBindTexture)(TEXTURE, t.id);
            (gl.glGenerateMipmap)(TEXTURE);
            (gl.glTexParameteri)(TEXTURE, 0x2801, 0x2701);
            t.small = true;
        }
        t.id
    }
    unsafe fn ramp(&mut self, lut: &Lut, key: u64) -> c_uint {
        let gl = &self.gl;
        let t = self.ramps.entry(key).or_insert_with(|| {
            let mut t = Texture { id: texture(gl), version: 0, size: (0, 0), small: false, used: 0 };
            (gl.glActiveTexture)(0x84C0);
            upload(gl, &mut t, (256, 1), &lut[..]);
            t
        });
        t.used = self.turn;
        t.id
    }
    /// Make what is painted below soft, into the last of the textures for it.
    unsafe fn frost(&mut self, b: IRect, sigma: f32, screen: (i32, i32), part: IRect, target: c_uint) {
        const Q: i32 = 4;
        let (gl, p) = (&self.gl, &self.soft);
        let (w, h) = (b.x1 - b.x0, b.y1 - b.y0);
        let (nw, nh) = ((w / Q).max(1), (h / Q).max(1));
        let level = (w.max(h).max(1).ilog2()).min(2) as f32;
        let plain = |id| {
            (gl.glBindTexture)(TEXTURE, id);
            [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812F), (0x2803, 0x812F)].iter().for_each(|(k, v)| (gl.glTexParameteri)(TEXTURE, *k, *v));
        };
        (gl.glActiveTexture)(0x84C0);
        plain(self.below[0]);
        (gl.glCopyTexImage2D)(TEXTURE, 0, RGBA, b.x0, screen.1 - b.y1, w, h, 0);
        (gl.glGenerateMipmap)(TEXTURE);
        (gl.glTexParameteri)(TEXTURE, 0x2801, 0x2701);
        (gl.glDisable)(SCISSOR);
        (gl.glDisable)(BLEND);
        (gl.glUseProgram)(p.id);
        (gl.glUniform2f)(p.at[SCREEN], nw as f32, nh as f32);
        (gl.glUniform4fv)(p.at[BOX], 1, [0.0, 0.0, nw as f32, nh as f32].as_ptr());
        (gl.glUniform1i)(p.at[TA], 0);
        (gl.glUniform1f)(p.at[SIGMA], (sigma / Q as f32).max(0.1));
        (gl.glBindFramebuffer)(FRAMEBUFFER, self.frame);
        (gl.glViewport)(0, 0, nw, nh);
        for (from, to, way, level) in [(0, 1, [1.0 / nw as f32, 0.0], level), (1, 2, [0.0, 1.0 / nh as f32], 0.0)] {
            plain(self.below[to]);
            (gl.glTexImage2D)(TEXTURE, 0, 0x8058, nw, nh, 0, RGBA, BYTES, std::ptr::null());
            (gl.glFramebufferTexture2D)(FRAMEBUFFER, 0x8CE0, TEXTURE, self.below[to], 0);
            (gl.glBindTexture)(TEXTURE, self.below[from]);
            (gl.glUniform2f)(p.at[WAY], way[0], way[1]);
            (gl.glUniform1f)(p.at[LEVEL], level);
            (gl.glDrawArrays)(5, 0, 4);
        }
        (gl.glBindFramebuffer)(FRAMEBUFFER, target);
        (gl.glViewport)(0, 0, screen.0, screen.1);
        (gl.glEnable)(SCISSOR);
        (gl.glScissor)(part.x0, screen.1 - part.y1, part.x1 - part.x0, part.y1 - part.y0);
        self.ready(screen);
    }
}
impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            (self.egl.eglMakeCurrent)(self.display, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            (self.egl.eglDestroyContext)(self.display, self.context);
            // For windows that are still there this makes letting go of them do nothing.
            (self.egl.eglTerminate)(self.display);
        }
    }
}

struct Source {
    kind: c_int,
    v: [f32; 4],
    m: Affine,
    size: [f32; 2],
    level: f32,
    texture: c_uint,
}
impl Default for Source {
    fn default() -> Source {
        Source { kind: 0, v: [0.0; 4], m: Affine([0.0; 6]), size: [1.0; 2], level: 0.0, texture: 0 }
    }
}

unsafe fn texture(gl: &Gl) -> c_uint {
    let mut id = 0;
    (gl.glActiveTexture)(0x84C0);
    (gl.glGenTextures)(1, &mut id);
    (gl.glBindTexture)(TEXTURE, id);
    // Soft between the pixels, no more than the edge outside, and blue where OpenGL has red.
    let how = [(0x2801, 0x2601), (0x2800, 0x2601), (0x2802, 0x812F), (0x2803, 0x812F), (0x8E42, 0x1905), (0x8E44, 0x1903)];
    how.iter().for_each(|(k, v)| (gl.glTexParameteri)(TEXTURE, *k, *v));
    id
}
unsafe fn upload(gl: &Gl, t: &mut Texture, size: (u32, u32), data: &[u32]) {
    assert_eq!(data.len(), (size.0 * size.1) as usize);
    let (w, h, px) = (size.0 as c_int, size.1 as c_int, data.as_ptr() as *const c_void);
    (gl.glBindTexture)(TEXTURE, t.id);
    if t.size == size {
        (gl.glTexSubImage2D)(TEXTURE, 0, 0, 0, w, h, RGBA, BYTES, px);
    } else {
        (gl.glTexImage2D)(TEXTURE, 0, 0x8058, w, h, 0, RGBA, BYTES, px);
        t.size = size;
    }
    (gl.glTexParameteri)(TEXTURE, 0x2801, 0x2601);
    t.small = false;
}
unsafe fn program(gl: &Gl, colours: &str) -> Result<Program> {
    let id = (gl.glCreateProgram)();
    for (kind, source) in [(0x8B31, CORNERS), (0x8B30, colours)] {
        let s = (gl.glCreateShader)(kind);
        (gl.glShaderSource)(s, 1, &(source.as_ptr() as *const c_char), &(source.len() as c_int));
        (gl.glCompileShader)(s);
        let mut ok = 0;
        (gl.glGetShaderiv)(s, 0x8B81, &mut ok);
        if ok == 0 {
            let mut log = [0 as c_char; 1024];
            (gl.glGetShaderInfoLog)(s, 1023, std::ptr::null_mut(), log.as_mut_ptr());
            return Err(text(log.as_ptr()));
        }
        (gl.glAttachShader)(id, s);
    }
    (gl.glLinkProgram)(id);
    let mut ok = 0;
    (gl.glGetProgramiv)(id, 0x8B82, &mut ok);
    if ok == 0 {
        return Err("the program for the graphics card does not fit together".into());
    }
    let at = NAMES.map(|n| (gl.glGetUniformLocation)(id, n.as_ptr()));
    Ok(Program { id, at })
}

/// Add a part that must not be painted twice as often as needed.
fn add(to: &mut Vec<IRect>, r: IRect) {
    if !to.iter().any(|t| t.with(r) == *t) {
        to.retain(|t| t.with(r) != r);
        to.push(r);
    }
    if to.len() > 12 {
        let all = to.drain(..).fold(IRect::default(), IRect::with);
        to.push(all);
    }
}
/// The area without what is surely cut out of its middle.
fn around(a: IRect, cuts: &[(Round, bool)]) -> Vec<IRect> {
    let inner = |r: &Round| {
        // As far in as the corners reach, and a pixel for the soft edge.
        let d = r.r * 0.3 + 1.0;
        IRect::new((r.x0 + d).ceil() as i32, (r.y0 + d).ceil() as i32, (r.x1 - d).floor() as i32, (r.y1 - d).floor() as i32).and(a)
    };
    let Some(i) = cuts.iter().filter(|c| c.1).map(|c| inner(&c.0)).filter(|i| !i.empty()).max_by_key(|i| i.area()) else { return vec![a] };
    let all = [IRect::new(a.x0, a.y0, a.x1, i.y0), IRect::new(a.x0, i.y1, a.x1, a.y1), IRect::new(a.x0, i.y0, i.x0, i.y1), IRect::new(i.x1, i.y0, a.x1, i.y1)];
    all.into_iter().filter(|r| !r.empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_middle_of_a_frame_is_left_out() {
        let a = IRect::new(0, 0, 100, 80);
        let r = Round { x0: 10.0, y0: 10.0, x1: 90.0, y1: 70.0, r: 10.0 };
        assert_eq!(around(a, &[(r, false)]), [a]);
        let parts = around(a, &[(r, true)]);
        let area: i64 = parts.iter().map(|p| p.area()).sum();
        assert_eq!(area, 100 * 80 - 72 * 52);
        assert!(parts.iter().enumerate().all(|(i, p)| parts[i + 1..].iter().all(|q| p.and(*q).empty())));
    }
    #[test]
    fn parts_are_not_kept_twice() {
        let mut v = vec![IRect::new(0, 0, 50, 50)];
        add(&mut v, IRect::new(10, 10, 20, 20));
        assert_eq!(v.len(), 1);
        add(&mut v, IRect::new(0, 0, 60, 60));
        assert_eq!(v, [IRect::new(0, 0, 60, 60)]);
    }
}
