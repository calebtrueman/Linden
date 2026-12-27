//! Glass, springs and light are described to a compositor: a tree of visuals whose numbers move by
//! themselves. Windows has one built in. Here is the same tree for systems without it, with the same
//! names, so the code that describes the interface is one and the same on both.
//!
//! Only what Smooth uses is here. `tree` holds the visuals and their numbers, `expr` the formulas that tie
//! them together, `stage` turns a tree into pixels and paints no more than what changed.
#![allow(non_snake_case, non_camel_case_types, clippy::missing_safety_doc)]
mod expr;
mod pixels;
mod stage;
mod tree;

pub use pixels::{dim, over, IRect, Round, Surface};
pub use stage::{stage, Affine, Frame, Item, Lut, Paint, Picture, Stage};
pub use tree::{changes, mark};

pub use Foundation::Numerics::{Vector2, Vector3};

pub mod core {
    use std::borrow::Cow;
    use std::fmt;

    pub use crate::tree::Interface;
    pub use crate::{h, w};

    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct Error(String);
    impl Error {
        pub fn new(message: impl Into<String>) -> Error {
            Error(message.into())
        }
        pub fn empty() -> Error {
            Error(String::new())
        }
        pub fn message(&self) -> String {
            self.0.clone()
        }
    }
    impl fmt::Display for Error {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str(&self.0)
        }
    }
    impl std::error::Error for Error {}
    impl From<std::io::Error> for Error {
        fn from(e: std::io::Error) -> Error {
            Error(e.to_string())
        }
    }
    pub type Result<T> = std::result::Result<T, Error>;

    #[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
    pub struct HSTRING(Cow<'static, str>);
    impl HSTRING {
        pub const fn fixed(s: &'static str) -> HSTRING {
            HSTRING(Cow::Borrowed(s))
        }
        pub fn as_str(&self) -> &str {
            &self.0
        }
    }
    impl From<&str> for HSTRING {
        fn from(s: &str) -> HSTRING {
            HSTRING(Cow::Owned(s.into()))
        }
    }
    impl From<String> for HSTRING {
        fn from(s: String) -> HSTRING {
            HSTRING(Cow::Owned(s))
        }
    }
    impl fmt::Display for HSTRING {
        fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str(&self.0)
        }
    }
}

#[macro_export]
macro_rules! h {
    ($s:literal) => {{
        static S: $crate::core::HSTRING = $crate::core::HSTRING::fixed($s);
        &S
    }};
}
#[macro_export]
macro_rules! w {
    ($s:literal) => {
        $crate::h!($s)
    };
}

pub mod Foundation {
    use crate::core::Result;

    pub mod Numerics {
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct Vector2 {
            pub X: f32,
            pub Y: f32,
        }
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub struct Vector3 {
            pub X: f32,
            pub Y: f32,
            pub Z: f32,
        }
    }
    /// In steps of 100 ns.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct TimeSpan {
        pub Duration: i64,
    }
    impl TimeSpan {
        pub(crate) fn secs(self) -> f64 {
            self.Duration as f64 / 1e7
        }
    }
    #[derive(Clone, Copy, Debug)]
    pub struct IReference<T>(pub(crate) T);
    pub struct PropertyValue(f32);
    impl PropertyValue {
        pub fn CreateSingle(v: f32) -> Result<PropertyValue> {
            Ok(PropertyValue(v))
        }
        pub fn cast(&self) -> Result<IReference<f32>> {
            Ok(IReference(self.0))
        }
    }
}

pub mod Graphics {
    pub mod Effects {
        /// What an effect does to its source.
        #[derive(Clone, Copy, Debug, PartialEq)]
        pub enum IGraphicsEffect {
            Saturation(f32),
            Blur(f32),
        }
        #[derive(Clone, Copy, Debug)]
        pub struct IGraphicsEffectSource;
    }
}

pub mod UI {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct Color {
        pub A: u8,
        pub R: u8,
        pub G: u8,
        pub B: u8,
    }
    pub mod Composition {
        pub use crate::tree::*;
        pub mod Desktop {
            pub use crate::stage::DesktopWindowTarget;
        }
    }
}

pub mod Win32 {
    pub mod Foundation {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct RECT {
            pub left: i32,
            pub top: i32,
            pub right: i32,
            pub bottom: i32,
        }
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct WPARAM(pub usize);
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct LPARAM(pub isize);
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub struct HWND(pub isize);
    }
    pub mod System {
        pub mod WinRT {
            //! Windows wants a thread prepared for its compositor. This one needs nothing.
            use crate::core::Result;
            #[derive(Clone, Copy)]
            pub struct Nothing;
            pub const RO_INIT_SINGLETHREADED: Nothing = Nothing;
            pub const DQTYPE_THREAD_CURRENT: Nothing = Nothing;
            pub const DQTAT_COM_STA: Nothing = Nothing;
            #[allow(non_snake_case)]
            pub struct DispatcherQueueOptions {
                pub dwSize: u32,
                pub threadType: Nothing,
                pub apartmentType: Nothing,
            }
            /// # Safety
            /// None is needed here; the one of Windows does.
            pub unsafe fn RoInitialize(_: Nothing) -> Result<()> {
                Ok(())
            }
            /// # Safety
            /// None is needed here; the one of Windows does.
            pub unsafe fn CreateDispatcherQueueController(_: DispatcherQueueOptions) -> Result<Nothing> {
                Ok(Nothing)
            }
            pub mod Composition {
                pub use crate::stage::ICompositorDesktopInterop;
            }
        }
    }
    pub mod UI {
        pub mod Input {
            /// The numbers of keys. Those of X11 are turned into these where they come in.
            pub mod KeyboardAndMouse {
                #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
                pub struct VIRTUAL_KEY(pub u16);
                macro_rules! keys {
                    ($($n:ident = $v:literal),* $(,)?) => { $(pub const $n: VIRTUAL_KEY = VIRTUAL_KEY($v);)* };
                }
                keys! {
                    VK_BACK = 0x08, VK_TAB = 0x09, VK_RETURN = 0x0D, VK_SHIFT = 0x10, VK_CONTROL = 0x11, VK_MENU = 0x12,
                    VK_PAUSE = 0x13, VK_CAPITAL = 0x14, VK_ESCAPE = 0x1B, VK_SPACE = 0x20, VK_PRIOR = 0x21, VK_NEXT = 0x22,
                    VK_END = 0x23, VK_HOME = 0x24, VK_LEFT = 0x25, VK_UP = 0x26, VK_RIGHT = 0x27, VK_DOWN = 0x28,
                    VK_SNAPSHOT = 0x2C, VK_INSERT = 0x2D, VK_DELETE = 0x2E,
                    VK_0 = 0x30, VK_1 = 0x31, VK_2 = 0x32, VK_3 = 0x33, VK_4 = 0x34, VK_5 = 0x35, VK_6 = 0x36, VK_7 = 0x37, VK_8 = 0x38, VK_9 = 0x39,
                    VK_A = 0x41, VK_B = 0x42, VK_C = 0x43, VK_D = 0x44, VK_E = 0x45, VK_F = 0x46, VK_G = 0x47, VK_H = 0x48, VK_I = 0x49, VK_J = 0x4A,
                    VK_K = 0x4B, VK_L = 0x4C, VK_M = 0x4D, VK_N = 0x4E, VK_O = 0x4F, VK_P = 0x50, VK_Q = 0x51, VK_R = 0x52, VK_S = 0x53, VK_T = 0x54,
                    VK_U = 0x55, VK_V = 0x56, VK_W = 0x57, VK_X = 0x58, VK_Y = 0x59, VK_Z = 0x5A,
                    VK_LWIN = 0x5B, VK_RWIN = 0x5C, VK_APPS = 0x5D,
                    VK_NUMPAD0 = 0x60, VK_NUMPAD1 = 0x61, VK_NUMPAD2 = 0x62, VK_NUMPAD3 = 0x63, VK_NUMPAD4 = 0x64, VK_NUMPAD5 = 0x65,
                    VK_NUMPAD6 = 0x66, VK_NUMPAD7 = 0x67, VK_NUMPAD8 = 0x68, VK_NUMPAD9 = 0x69,
                    VK_F1 = 0x70, VK_F2 = 0x71, VK_F3 = 0x72, VK_F4 = 0x73, VK_F5 = 0x74, VK_F6 = 0x75, VK_F7 = 0x76, VK_F8 = 0x77,
                    VK_F9 = 0x78, VK_F10 = 0x79, VK_F11 = 0x7A, VK_F12 = 0x7B,
                    VK_LSHIFT = 0xA0, VK_RSHIFT = 0xA1, VK_LCONTROL = 0xA2, VK_RCONTROL = 0xA3, VK_LMENU = 0xA4, VK_RMENU = 0xA5,
                    VK_VOLUME_MUTE = 0xAD, VK_VOLUME_DOWN = 0xAE, VK_VOLUME_UP = 0xAF,
                    VK_OEM_1 = 0xBA, VK_OEM_PLUS = 0xBB, VK_OEM_COMMA = 0xBC, VK_OEM_MINUS = 0xBD, VK_OEM_PERIOD = 0xBE, VK_OEM_2 = 0xBF,
                    VK_OEM_3 = 0xC0, VK_OEM_4 = 0xDB, VK_OEM_5 = 0xDC, VK_OEM_6 = 0xDD, VK_OEM_7 = 0xDE,
                }
            }
        }
    }
}
