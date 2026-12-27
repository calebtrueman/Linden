//! Visuals, brushes and shapes, and the numbers that move them.
use crate::core::{Error, Result, HSTRING};
use crate::expr::{parse, Expr};
use crate::pixels::Surface;
use crate::Foundation::{IReference, TimeSpan};
use crate::Graphics::Effects::{IGraphicsEffect, IGraphicsEffectSource};
use crate::UI::Color;
use crate::{Vector2, Vector3};
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

thread_local!(static CHANGES: Cell<u64> = const { Cell::new(1) });

/// Counts every change to any tree of this thread. While it stays the same, only animations move things.
pub fn changes() -> u64 {
    CHANGES.get()
}
/// Something that is not in the tree, such as the pixels of a surface, has changed.
pub fn mark() {
    CHANGES.set(CHANGES.get() + 1);
}

/// The moment a tree is looked at, and when it will look different by itself.
pub(crate) struct Clock {
    pub now: Instant,
    next: Cell<Option<Instant>>,
    /// Which picture this is for, or 0 when things may still change while it is used. Within one picture nothing does.
    picture: u64,
    /// Something that was asked for since this was last cleared is moving, or will.
    moving: Cell<bool>,
}
impl Clock {
    pub fn at(now: Instant) -> Clock {
        Clock { now, next: Cell::new(None), picture: 0, moving: Cell::new(false) }
    }
    /// For going through the whole tree once: numbers that others are made of are worked out only the first time.
    pub fn picture(now: Instant) -> Clock {
        thread_local!(static COUNT: Cell<u64> = const { Cell::new(0) });
        COUNT.set(COUNT.get() + 1);
        Clock { picture: COUNT.get(), ..Clock::at(now) }
    }
    fn wake(&self, t: Instant) {
        self.moving.set(true);
        let t = t.max(self.now);
        self.next.set(Some(self.next.get().map_or(t, |n| n.min(t))));
    }
    /// `now` means with the very next picture.
    pub fn next(&self) -> Option<Instant> {
        self.next.get()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Container,
    Sprite,
    Shapes,
    Props,
    Rounded,
    Shape,
    Geometric,
    Inset,
    Paint,
    Stop,
    Shadow,
    Keys,
    Spring,
    Formula,
    Ease,
}

pub(crate) mod at {
    pub const X: usize = 0;
    pub const Y: usize = 1;
    pub const W: usize = 2;
    pub const H: usize = 3;
    pub const RADIUS: usize = 4;
    pub const OPACITY: usize = 4;
    pub const SCALE_X: usize = 5;
    pub const SCALE_Y: usize = 6;
    pub const CENTRE_X: usize = 7;
    pub const CENTRE_Y: usize = 8;
    pub const TURN: usize = 9;
}
const VISUAL: [&str; 10] = ["Offset.X", "Offset.Y", "Size.X", "Size.Y", "Opacity", "Scale.X", "Scale.Y", "CenterPoint.X", "CenterPoint.Y", "RotationAngleInDegrees"];
const ROUNDED: [&str; 6] = ["Offset.X", "Offset.Y", "Size.X", "Size.Y", "CornerRadius.X", "CornerRadius.Y"];

#[derive(Clone)]
enum Source {
    Kept(Rc<Node>, usize),
    /// A visual may hold what follows it, so what follows must not hold the visual.
    Loose(Weak<Node>, usize),
    Own(usize),
}
#[derive(Clone)]
pub(crate) enum Param {
    Node(Rc<Node>),
    Num(f32),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Curve {
    Linear,
    /// Stays until the end.
    Step,
    Bezier([f32; 4]),
}
impl Curve {
    fn at(self, t: f32) -> f32 {
        match self {
            Curve::Linear => t,
            Curve::Step => (t >= 1.0) as u8 as f32,
            Curve::Bezier([x1, y1, x2, y2]) => {
                let f = |a: f32, b: f32, s: f32| 3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s;
                let (mut low, mut high) = (0.0, 1.0);
                for _ in 0..22 {
                    let mid = (low + high) / 2.0;
                    if f(x1, x2, mid) < t {
                        low = mid;
                    } else {
                        high = mid;
                    }
                }
                f(y1, y2, (low + high) / 2.0)
            }
        }
    }
}

#[derive(Clone)]
enum Run {
    Formula(Expr<Source>),
    Spring { start: Instant, from: f32, to: f32, speed: f32, omega: f32, zeta: f32 },
    Keys { start: Instant, time: f64, keys: Vec<(f32, f32, Curve)>, forever: bool },
}

fn spring(from: f32, to: f32, speed: f32, omega: f32, zeta: f32, t: f32) -> (f32, f32) {
    let x = from - to;
    if zeta < 0.9999 {
        let w = omega * (1.0 - zeta * zeta).sqrt();
        let b = (speed + zeta * omega * x) / w;
        let (e, (s, c)) = ((-zeta * omega * t).exp(), (w * t).sin_cos());
        let y = e * (x * c + b * s);
        (to + y, -zeta * omega * y + e * w * (b * c - x * s))
    } else {
        let b = speed + omega * x;
        let e = (-omega * t).exp();
        (to + e * (x + b * t), e * (b - omega * (x + b * t)))
    }
}

/// Steps too small to be seen are left out, so that the slow end of a movement is not painted again and again. Between
/// large numbers, which are pixels, a step is a sixteenth of one; small ones are sizes and strengths.
fn step(v: f32, way: f32) -> f32 {
    let n = if way.abs() > 4.0 { 16.0 } else { 4096.0 };
    (v * n).round() / n
}
/// How close to its end a movement is over.
fn close(way: f32) -> f32 {
    if way.abs() > 4.0 {
        0.03
    } else {
        0.001
    }
}

impl Run {
    fn value(&self, own: &Node, clock: &Clock) -> f32 {
        match self {
            Run::Formula(e) => e.value(&|s| match s {
                Source::Kept(n, i) => n.get(*i, clock),
                Source::Loose(n, i) => n.upgrade().map_or(0.0, |n| n.get(*i, clock)),
                Source::Own(i) => own.get(*i, clock),
            }),
            Run::Spring { start, from, to, speed, omega, zeta } => {
                let Some(t) = clock.now.checked_duration_since(*start) else {
                    clock.wake(*start);
                    return *from;
                };
                let t = t.as_secs_f32();
                // What is left can only be less than this.
                let reach = ((from - to).abs() + speed.abs() / omega) * (-zeta.min(1.0) * omega * t).exp() * (1.0 + omega * t);
                if reach < close(from - to) {
                    return *to;
                }
                clock.wake(clock.now);
                step(spring(*from, *to, *speed, *omega, *zeta, t).0, from - to)
            }
            Run::Keys { start, time, keys, forever } => {
                let Some(t) = clock.now.checked_duration_since(*start) else {
                    clock.wake(*start);
                    return keys[0].1;
                };
                let turns = t.as_secs_f64() / time;
                let last = keys[keys.len() - 1];
                if turns >= 1.0 && !forever {
                    return last.1;
                }
                let k = turns.fract() as f32;
                let Some(i) = keys.iter().position(|key| key.0 > k) else { return last.1 };
                if i == 0 {
                    return keys[0].1;
                }
                let (a, b) = (keys[i - 1], keys[i]);
                if a.1 == b.1 || matches!(b.2, Curve::Step) {
                    let end = (turns.floor() + b.0 as f64) * time;
                    if i + 1 < keys.len() || *forever || a.1 != b.1 {
                        clock.wake(*start + Duration::from_secs_f64(end + 0.0005));
                    }
                } else {
                    clock.wake(clock.now);
                }
                step(a.1 + (b.1 - a.1) * b.2.at((k - a.0) / (b.0 - a.0)), b.1 - a.1)
            }
        }
    }
    fn speed(&self, now: Instant) -> f32 {
        match self {
            Run::Spring { start, from, to, speed, omega, zeta } => now.checked_duration_since(*start).map_or(0.0, |t| spring(*from, *to, *speed, *omega, *zeta, t.as_secs_f32()).1),
            _ => 0.0,
        }
    }
}

struct Chan {
    name: String,
    base: f32,
    run: Option<Run>,
    known: Cell<Known>,
}
/// What a number was when it was last worked out.
#[derive(Clone, Copy, Default)]
struct Known {
    picture: u64,
    value: f32,
    /// Nothing it is made of moves by itself, so it stays as long as nobody changes the tree: `CHANGES` back then, plus one.
    settled: u64,
}

#[derive(Default)]
pub(crate) struct Looks {
    pub children: Vec<Rc<Node>>,
    pub parent: Weak<Node>,
    pub hidden: bool,
    pub clip: Option<Rc<Node>>,
    pub brush: Option<Rc<Node>>,
    pub shadow: Option<Rc<Node>>,
}
pub(crate) enum Brush {
    Color(Color),
    Linear {
        from: Vector2,
        to: Vector2,
        absolute: bool,
        stops: Vec<Rc<Node>>,
    },
    Radial {
        stops: Vec<Rc<Node>>,
    },
    Surface {
        surface: Option<Rc<Surface>>,
        fill: bool,
    },
    Nine {
        inset: f32,
        source: Option<Rc<Node>>,
    },
    Mask {
        source: Option<Rc<Node>>,
        mask: Option<Rc<Node>>,
    },
    /// What is behind the window.
    Behind,
    /// What the window itself shows below.
    Below,
    Effect {
        effect: IGraphicsEffect,
        source: Option<Rc<Node>>,
    },
}
pub(crate) enum Data {
    None,
    Looks(Looks),
    Shape { geo: Rc<Node>, fill: Option<Rc<Node>>, stroke: Option<Rc<Node>>, line: f32 },
    Clip(Option<Rc<Node>>),
    Brush(Brush),
    Stop(Color),
    Shadow { mask: Option<Rc<Node>>, blur: f32, offset: Vector3, opacity: f32 },
    Keys { keys: Vec<(f32, f32, Curve)>, time: TimeSpan, delay: TimeSpan, forever: bool },
    Spring { zeta: f32, period: TimeSpan, delay: TimeSpan, from: Option<f32>, to: f32, speed: Option<f32> },
    Formula { text: String, params: Vec<(String, Param)> },
    Ease(Curve),
}

pub struct Node {
    pub(crate) kind: Kind,
    chans: RefCell<Vec<Chan>>,
    data: RefCell<Data>,
}

fn chans(names: &[&str]) -> Vec<Chan> {
    // A visual starts at its own size, and to be seen.
    let base = |n: &str| if n.starts_with("Scale") || n == "Opacity" { 1.0 } else { 0.0 };
    names.iter().map(|n| Chan { name: n.to_string(), base: base(n), run: None, known: Cell::default() }).collect()
}

impl Node {
    fn new(kind: Kind, data: Data) -> Rc<Node> {
        let c = match kind {
            Kind::Container | Kind::Sprite | Kind::Shapes => chans(&VISUAL),
            Kind::Rounded => chans(&ROUNDED),
            Kind::Paint => chans(&["Offset.X", "Offset.Y"]),
            Kind::Stop => chans(&["Offset"]),
            _ => vec![],
        };
        Rc::new(Node { kind, chans: RefCell::new(c), data: RefCell::new(data) })
    }
    fn visual(&self) -> bool {
        matches!(self.kind, Kind::Container | Kind::Sprite | Kind::Shapes)
    }
    pub(crate) fn data(&self) -> Ref<'_, Data> {
        self.data.borrow()
    }
    fn change(&self) -> RefMut<'_, Data> {
        mark();
        self.data.borrow_mut()
    }
    pub(crate) fn looks(&self) -> Option<Ref<'_, Looks>> {
        Ref::filter_map(self.data.borrow(), |d| if let Data::Looks(l) = d { Some(l) } else { None }).ok()
    }
    fn looks_mut(&self, f: impl FnOnce(&mut Looks)) {
        if let Data::Looks(l) = &mut *self.change() {
            f(l)
        }
    }
    pub(crate) fn get(&self, i: usize, clock: &Clock) -> f32 {
        let c = self.chans.borrow();
        match &c[i].run {
            None => c[i].base,
            Some(r) => {
                if clock.picture == 0 {
                    return r.value(self, clock);
                }
                let (k, tree) = (c[i].known.get(), changes() + 1);
                if k.settled == tree {
                    return k.value;
                }
                if k.picture == clock.picture {
                    clock.moving.set(true);
                    return k.value;
                }
                let before = clock.moving.replace(false);
                let value = r.value(self, clock);
                let moving = clock.moving.get();
                clock.moving.set(before || moving);
                c[i].known.set(Known { picture: clock.picture, value, settled: if moving { 0 } else { tree } });
                value
            }
        }
    }
    fn set(&self, i: usize, v: f32) {
        let mut c = self.chans.borrow_mut();
        if c[i].run.take().is_some() | (c[i].base != v) {
            c[i].base = v;
            mark();
        }
    }
    fn find(&self, name: &str) -> Option<usize> {
        self.chans.borrow().iter().position(|c| c.name == name)
    }
    /// One number by its whole name, or both sides of a vector.
    fn sides(&self, name: &str) -> Vec<usize> {
        match self.find(name) {
            Some(i) => vec![i],
            None => ["X", "Y"].iter().filter_map(|s| self.find(&format!("{name}.{s}"))).collect(),
        }
    }
    fn start(self: &Rc<Node>, name: &str, anim: &Node) -> Result<()> {
        let sides = self.sides(name);
        if sides.is_empty() {
            return Err(Error::new(format!("Nothing is called {name}")));
        }
        let now = Instant::now();
        let clock = Clock::at(now);
        let runs: Vec<Run> = match &*anim.data() {
            Data::Formula { text, params } => {
                let word = |w: &str| {
                    if let Some(rest) = w.strip_prefix("this.Target.") {
                        return self.find(rest).map(|i| Expr::Read(Source::Own(i)));
                    }
                    let (first, rest) = w.split_once('.').unwrap_or((w, ""));
                    match &params.iter().find(|p| p.0 == first)?.1 {
                        Param::Num(n) => rest.is_empty().then_some(Expr::Num(*n)),
                        Param::Node(n) => {
                            let i = n.find(rest)?;
                            Some(Expr::Read(if n.visual() { Source::Loose(Rc::downgrade(n), i) } else { Source::Kept(n.clone(), i) }))
                        }
                    }
                };
                parse(text, &word)?.into_iter().map(Run::Formula).collect()
            }
            Data::Keys { keys, time, delay, forever } => {
                let one = |i: &usize| {
                    let mut k = keys.clone();
                    k.sort_by(|a, b| a.0.total_cmp(&b.0));
                    if k.first().is_none_or(|f| f.0 > 0.0) {
                        k.insert(0, (0.0, self.get(*i, &clock), Curve::Linear));
                    }
                    Run::Keys { start: now + Duration::from_secs_f64(delay.secs()), time: time.secs().max(1e-4), keys: k, forever: *forever }
                };
                sides.iter().map(one).collect()
            }
            Data::Spring { zeta, period, delay, from, to, speed } => {
                let one = |i: &usize| {
                    let was = self.chans.borrow()[*i].run.as_ref().map_or(0.0, |r| r.speed(now));
                    Run::Spring {
                        start: now + Duration::from_secs_f64(delay.secs()),
                        from: from.unwrap_or_else(|| self.get(*i, &clock)),
                        to: *to,
                        speed: speed.unwrap_or(if from.is_none() { was } else { 0.0 }),
                        omega: (1.0 / period.secs().max(1e-4)) as f32,
                        zeta: *zeta,
                    }
                };
                sides.iter().map(one).collect()
            }
            _ => return Err(Error::new("This is not an animation")),
        };
        if runs.len() < sides.len() {
            return Err(Error::new(format!("{name} has more sides than the animation")));
        }
        let mut c = self.chans.borrow_mut();
        for (i, r) in sides.into_iter().zip(runs) {
            c[i].run = Some(r);
        }
        mark();
        Ok(())
    }
}

/// Everything of the tree is a node; the types only say which of its sides can be used.
pub trait Interface: Clone {
    #[doc(hidden)]
    fn node(&self) -> &Rc<Node>;
    #[doc(hidden)]
    fn wrap(n: Rc<Node>) -> Option<Self>;
    fn cast<T: Interface>(&self) -> Result<T> {
        T::wrap(self.node().clone()).ok_or_else(|| Error::new("This has no such side"))
    }
}

#[derive(Clone)]
pub struct CompositionObject(Rc<Node>);
impl Interface for CompositionObject {
    fn node(&self) -> &Rc<Node> {
        &self.0
    }
    fn wrap(n: Rc<Node>) -> Option<Self> {
        Some(Self(n))
    }
}
macro_rules! class {
    ($($t:ident: $base:ident = $($k:ident)|+;)*) => {$(
        #[derive(Clone)]
        pub struct $t($base);
        impl Deref for $t {
            type Target = $base;
            fn deref(&self) -> &$base {
                &self.0
            }
        }
        impl Interface for $t {
            fn node(&self) -> &Rc<Node> {
                self.0.node()
            }
            fn wrap(n: Rc<Node>) -> Option<Self> {
                if !matches!(n.kind, $(Kind::$k)|+) {
                    return None;
                }
                $base::wrap(n).map(Self)
            }
        }
    )*};
}
class! {
    Visual: CompositionObject = Container | Sprite | Shapes;
    ContainerVisual: Visual = Container | Sprite | Shapes;
    SpriteVisual: ContainerVisual = Sprite;
    ShapeVisual: ContainerVisual = Shapes;
    CompositionPropertySet: CompositionObject = Props;
    CompositionRoundedRectangleGeometry: CompositionObject = Rounded;
    CompositionSpriteShape: CompositionObject = Shape;
    CompositionClip: CompositionObject = Geometric | Inset;
    CompositionBrush: CompositionObject = Paint;
    CompositionGradientBrush: CompositionBrush = Paint;
    CompositionLinearGradientBrush: CompositionGradientBrush = Paint;
    CompositionRadialGradientBrush: CompositionGradientBrush = Paint;
    CompositionColorBrush: CompositionBrush = Paint;
    CompositionSurfaceBrush: CompositionBrush = Paint;
    CompositionNineGridBrush: CompositionBrush = Paint;
    CompositionMaskBrush: CompositionBrush = Paint;
    CompositionEffectBrush: CompositionBrush = Paint;
    CompositionColorGradientStop: CompositionObject = Stop;
    DropShadow: CompositionObject = Shadow;
    CompositionAnimation: CompositionObject = Keys | Spring | Formula;
    ScalarKeyFrameAnimation: CompositionAnimation = Keys;
    SpringScalarNaturalMotionAnimation: CompositionAnimation = Spring;
    ExpressionAnimation: CompositionAnimation = Formula;
    CompositionEasingFunction: CompositionObject = Ease;
    CubicBezierEasingFunction: CompositionEasingFunction = Ease;
    LinearEasingFunction: CompositionEasingFunction = Ease;
    StepEasingFunction: CompositionEasingFunction = Ease;
}

fn made<T: Interface>(kind: Kind, data: Data) -> Result<T> {
    T::wrap(Node::new(kind, data)).ok_or_else(Error::empty)
}
fn brush<T: Interface>(b: Brush) -> Result<T> {
    made(Kind::Paint, Data::Brush(b))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompositionStretch {
    None,
    Fill,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompositionMappingMode {
    Absolute,
    Relative,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnimationIterationBehavior {
    Count,
    Forever,
}
/// A value given for the start always counts during the delay.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AnimationDelayBehavior {
    SetInitialValueBeforeDelay,
}

pub struct CompositionEffectSourceParameter;
impl CompositionEffectSourceParameter {
    pub fn Create(_: &HSTRING) -> Result<Self> {
        Ok(Self)
    }
    pub fn cast<T: From<IGraphicsEffectSource>>(&self) -> Result<T> {
        Ok(IGraphicsEffectSource.into())
    }
}
pub struct CompositionEffectFactory(IGraphicsEffect);
impl CompositionEffectFactory {
    pub fn CreateBrush(&self) -> Result<CompositionEffectBrush> {
        brush(Brush::Effect { effect: self.0, source: None })
    }
}

#[derive(Clone)]
pub struct Compositor(());
impl Compositor {
    pub fn new() -> Result<Compositor> {
        Ok(Compositor(()))
    }
    pub fn cast<T: From<Compositor>>(&self) -> Result<T> {
        Ok(self.clone().into())
    }
    pub fn CreateContainerVisual(&self) -> Result<ContainerVisual> {
        made(Kind::Container, Data::Looks(Looks::default()))
    }
    pub fn CreateSpriteVisual(&self) -> Result<SpriteVisual> {
        made(Kind::Sprite, Data::Looks(Looks::default()))
    }
    pub fn CreateShapeVisual(&self) -> Result<ShapeVisual> {
        made(Kind::Shapes, Data::Looks(Looks::default()))
    }
    pub fn CreatePropertySet(&self) -> Result<CompositionPropertySet> {
        made(Kind::Props, Data::None)
    }
    pub fn CreateRoundedRectangleGeometry(&self) -> Result<CompositionRoundedRectangleGeometry> {
        made(Kind::Rounded, Data::None)
    }
    pub fn CreateSpriteShapeWithGeometry(&self, geo: &CompositionRoundedRectangleGeometry) -> Result<CompositionSpriteShape> {
        made(Kind::Shape, Data::Shape { geo: geo.node().clone(), fill: None, stroke: None, line: 1.0 })
    }
    pub fn CreateGeometricClipWithGeometry(&self, geo: &CompositionRoundedRectangleGeometry) -> Result<CompositionClip> {
        made(Kind::Geometric, Data::Clip(Some(geo.node().clone())))
    }
    pub fn CreateInsetClip(&self) -> Result<CompositionClip> {
        made(Kind::Inset, Data::Clip(None))
    }
    pub fn CreateColorBrushWithColor(&self, c: Color) -> Result<CompositionColorBrush> {
        brush(Brush::Color(c))
    }
    pub fn CreateLinearGradientBrush(&self) -> Result<CompositionLinearGradientBrush> {
        brush(Brush::Linear { from: Vector2::default(), to: Vector2 { X: 1.0, Y: 0.0 }, absolute: false, stops: vec![] })
    }
    pub fn CreateRadialGradientBrush(&self) -> Result<CompositionRadialGradientBrush> {
        brush(Brush::Radial { stops: vec![] })
    }
    pub fn CreateColorGradientStopWithOffsetAndColor(&self, at: f32, c: Color) -> Result<CompositionColorGradientStop> {
        let s: CompositionColorGradientStop = made(Kind::Stop, Data::Stop(c))?;
        s.node().set(0, at);
        Ok(s)
    }
    pub fn CreateSurfaceBrush(&self) -> Result<CompositionSurfaceBrush> {
        brush(Brush::Surface { surface: None, fill: false })
    }
    pub fn CreateNineGridBrush(&self) -> Result<CompositionNineGridBrush> {
        brush(Brush::Nine { inset: 0.0, source: None })
    }
    pub fn CreateMaskBrush(&self) -> Result<CompositionMaskBrush> {
        brush(Brush::Mask { source: None, mask: None })
    }
    pub fn CreateHostBackdropBrush(&self) -> Result<CompositionBrush> {
        brush(Brush::Behind)
    }
    pub fn CreateBackdropBrush(&self) -> Result<CompositionBrush> {
        brush(Brush::Below)
    }
    pub fn CreateEffectFactory(&self, e: &IGraphicsEffect) -> Result<CompositionEffectFactory> {
        Ok(CompositionEffectFactory(*e))
    }
    pub fn CreateDropShadow(&self) -> Result<DropShadow> {
        made(Kind::Shadow, Data::Shadow { mask: None, blur: 9.0, offset: Vector3::default(), opacity: 1.0 })
    }
    pub fn CreateScalarKeyFrameAnimation(&self) -> Result<ScalarKeyFrameAnimation> {
        made(Kind::Keys, Data::Keys { keys: vec![], time: TimeSpan { Duration: 10_000 }, delay: TimeSpan::default(), forever: false })
    }
    pub fn CreateSpringScalarAnimation(&self) -> Result<SpringScalarNaturalMotionAnimation> {
        made(Kind::Spring, Data::Spring { zeta: 0.85, period: TimeSpan { Duration: 500_000 }, delay: TimeSpan::default(), from: None, to: 0.0, speed: None })
    }
    pub fn CreateExpressionAnimationWithExpression(&self, e: &HSTRING) -> Result<ExpressionAnimation> {
        made(Kind::Formula, Data::Formula { text: e.to_string(), params: vec![] })
    }
    pub fn CreateCubicBezierEasingFunction(&self, a: Vector2, b: Vector2) -> Result<CubicBezierEasingFunction> {
        made(Kind::Ease, Data::Ease(Curve::Bezier([a.X, a.Y, b.X, b.Y])))
    }
    pub fn CreateLinearEasingFunction(&self) -> Result<LinearEasingFunction> {
        made(Kind::Ease, Data::Ease(Curve::Linear))
    }
    pub fn CreateStepEasingFunctionWithStepCount(&self, _: i32) -> Result<StepEasingFunction> {
        made(Kind::Ease, Data::Ease(Curve::Step))
    }
}

impl CompositionObject {
    pub fn Compositor(&self) -> Result<Compositor> {
        Compositor::new()
    }
    pub fn StartAnimation(&self, name: &HSTRING, a: &impl Interface) -> Result<()> {
        self.0.start(name.as_str(), a.node())
    }
    /// The number stays where the animation has got to.
    pub fn StopAnimation(&self, name: &HSTRING) -> Result<()> {
        let clock = Clock::at(Instant::now());
        for i in self.0.sides(name.as_str()) {
            let v = self.0.get(i, &clock);
            self.0.set(i, v);
        }
        Ok(())
    }
    fn two(&self, i: usize, v: Vector2) -> Result<()> {
        self.0.set(i, v.X);
        self.0.set(i + 1, v.Y);
        Ok(())
    }
}

impl Visual {
    pub fn SetOffset(&self, v: Vector3) -> Result<()> {
        self.two(at::X, Vector2 { X: v.X, Y: v.Y })
    }
    pub fn SetSize(&self, v: Vector2) -> Result<()> {
        self.two(at::W, v)
    }
    pub fn Size(&self) -> Result<Vector2> {
        let clock = Clock::at(Instant::now());
        Ok(Vector2 { X: self.node().get(at::W, &clock), Y: self.node().get(at::H, &clock) })
    }
    pub fn SetCenterPoint(&self, v: Vector3) -> Result<()> {
        self.two(at::CENTRE_X, Vector2 { X: v.X, Y: v.Y })
    }
    pub fn SetScale(&self, v: Vector3) -> Result<()> {
        self.two(at::SCALE_X, Vector2 { X: v.X, Y: v.Y })
    }
    pub fn SetRotationAngleInDegrees(&self, v: f32) -> Result<()> {
        self.node().set(at::TURN, v);
        Ok(())
    }
    pub fn SetOpacity(&self, v: f32) -> Result<()> {
        self.node().set(at::OPACITY, v);
        Ok(())
    }
    pub fn SetIsVisible(&self, on: bool) -> Result<()> {
        self.node().looks_mut(|l| l.hidden = !on);
        Ok(())
    }
    pub fn SetClip(&self, c: &impl Interface) -> Result<()> {
        self.node().looks_mut(|l| l.clip = Some(c.node().clone()));
        Ok(())
    }
    pub fn Parent(&self) -> Result<ContainerVisual> {
        let p = self.node().looks().and_then(|l| l.parent.upgrade());
        p.and_then(ContainerVisual::wrap).ok_or_else(|| Error::new("It hangs nowhere"))
    }
}
impl ContainerVisual {
    pub fn Children(&self) -> Result<VisualCollection> {
        Ok(VisualCollection(self.node().clone()))
    }
}
impl SpriteVisual {
    pub fn SetBrush(&self, b: &impl Interface) -> Result<()> {
        self.node().looks_mut(|l| l.brush = Some(b.node().clone()));
        Ok(())
    }
    pub fn SetShadow(&self, s: &DropShadow) -> Result<()> {
        self.node().looks_mut(|l| l.shadow = Some(s.node().clone()));
        Ok(())
    }
}

pub struct VisualCollection(Rc<Node>);
impl VisualCollection {
    fn put(&self, v: &impl Interface, place: impl FnOnce(&[Rc<Node>]) -> usize) -> Result<()> {
        let v = v.node();
        // Without this a tree could hold itself, and painting it would never end.
        let mut up = Some(self.0.clone());
        while let Some(n) = up {
            if Rc::ptr_eq(&n, v) {
                return Err(Error::new("A visual cannot hang on itself"));
            }
            up = n.looks().and_then(|l| l.parent.upgrade());
        }
        if v.looks().is_some_and(|l| l.parent.strong_count() > 0) {
            return Err(Error::new("The visual hangs somewhere else"));
        }
        v.looks_mut(|l| l.parent = Rc::downgrade(&self.0));
        self.0.looks_mut(|l| {
            let i = place(&l.children);
            l.children.insert(i, v.clone());
        });
        Ok(())
    }
    pub fn InsertAtTop(&self, v: &impl Interface) -> Result<()> {
        self.put(v, |c| c.len())
    }
    pub fn InsertAtBottom(&self, v: &impl Interface) -> Result<()> {
        self.put(v, |_| 0)
    }
    pub fn InsertAbove(&self, v: &impl Interface, other: &impl Interface) -> Result<()> {
        self.put(v, |c| c.iter().position(|x| Rc::ptr_eq(x, other.node())).map_or(c.len(), |i| i + 1))
    }
    pub fn Remove(&self, v: &impl Interface) -> Result<()> {
        let mut found = false;
        self.0.looks_mut(|l| {
            l.children.retain(|x| {
                let it = Rc::ptr_eq(x, v.node());
                found |= it;
                !it
            })
        });
        if !found {
            return Err(Error::new("The visual does not hang here"));
        }
        v.node().looks_mut(|l| l.parent = Weak::new());
        Ok(())
    }
}
/// The parts of a shape visual, or of a gradient.
pub struct List<T>(Rc<Node>, std::marker::PhantomData<T>);
impl<T: Interface> List<T> {
    fn with<R>(&self, f: impl FnOnce(&mut Vec<Rc<Node>>) -> R) -> Result<R> {
        match &mut *self.0.change() {
            Data::Looks(l) => Ok(f(&mut l.children)),
            Data::Brush(Brush::Linear { stops, .. } | Brush::Radial { stops }) => Ok(f(stops)),
            _ => Err(Error::new("This has no parts")),
        }
    }
    pub fn Append(&self, t: &T) -> Result<()> {
        self.with(|v| v.push(t.node().clone()))
    }
    pub fn Size(&self) -> Result<u32> {
        self.with(|v| v.len() as u32)
    }
    pub fn GetAt(&self, i: u32) -> Result<T> {
        self.with(|v| v.get(i as usize).cloned())?.and_then(T::wrap).ok_or_else(|| Error::new("There is no such part"))
    }
}
impl ShapeVisual {
    pub fn Shapes(&self) -> Result<List<CompositionSpriteShape>> {
        Ok(List(self.node().clone(), Default::default()))
    }
}
impl CompositionGradientBrush {
    pub fn ColorStops(&self) -> Result<List<CompositionColorGradientStop>> {
        Ok(List(self.node().clone(), Default::default()))
    }
}

impl CompositionPropertySet {
    pub fn InsertScalar(&self, name: &HSTRING, v: f32) -> Result<()> {
        let n = self.node();
        match n.find(name.as_str()) {
            Some(i) => n.set(i, v),
            None => n.chans.borrow_mut().push(Chan { name: name.to_string(), base: v, run: None, known: Cell::default() }),
        }
        Ok(())
    }
}
impl CompositionRoundedRectangleGeometry {
    pub fn SetOffset(&self, v: Vector2) -> Result<()> {
        self.two(at::X, v)
    }
    pub fn SetSize(&self, v: Vector2) -> Result<()> {
        self.two(at::W, v)
    }
    pub fn SetCornerRadius(&self, v: Vector2) -> Result<()> {
        self.two(at::RADIUS, v)
    }
}

/// Setters for one field of what a node holds.
macro_rules! set {
    ($self:ident, $p:pat => $e:expr) => {{
        if let $p = &mut *$self.node().change() {
            $e;
        }
        Ok(())
    }};
}
impl CompositionSpriteShape {
    pub fn SetStrokeThickness(&self, v: f32) -> Result<()> {
        set!(self, Data::Shape { line, .. } => *line = v)
    }
    pub fn SetStrokeBrush(&self, b: &impl Interface) -> Result<()> {
        set!(self, Data::Shape { stroke, .. } => *stroke = Some(b.node().clone()))
    }
    pub fn SetFillBrush(&self, b: &impl Interface) -> Result<()> {
        set!(self, Data::Shape { fill, .. } => *fill = Some(b.node().clone()))
    }
}
impl CompositionLinearGradientBrush {
    pub fn SetStartPoint(&self, v: Vector2) -> Result<()> {
        set!(self, Data::Brush(Brush::Linear { from, .. }) => *from = v)
    }
    pub fn SetEndPoint(&self, v: Vector2) -> Result<()> {
        set!(self, Data::Brush(Brush::Linear { to, .. }) => *to = v)
    }
    pub fn SetMappingMode(&self, m: CompositionMappingMode) -> Result<()> {
        set!(self, Data::Brush(Brush::Linear { absolute, .. }) => *absolute = m == CompositionMappingMode::Absolute)
    }
}
impl CompositionSurfaceBrush {
    pub fn SetSurface(&self, s: &Rc<Surface>) -> Result<()> {
        set!(self, Data::Brush(Brush::Surface { surface, .. }) => *surface = Some(s.clone()))
    }
    pub fn SetStretch(&self, s: CompositionStretch) -> Result<()> {
        set!(self, Data::Brush(Brush::Surface { fill, .. }) => *fill = s == CompositionStretch::Fill)
    }
}
impl CompositionNineGridBrush {
    pub fn SetInsets(&self, v: f32) -> Result<()> {
        set!(self, Data::Brush(Brush::Nine { inset, .. }) => *inset = v)
    }
    pub fn SetSource(&self, b: &impl Interface) -> Result<()> {
        set!(self, Data::Brush(Brush::Nine { source, .. }) => *source = Some(b.node().clone()))
    }
}
impl CompositionMaskBrush {
    pub fn SetSource(&self, b: &impl Interface) -> Result<()> {
        set!(self, Data::Brush(Brush::Mask { source, .. }) => *source = Some(b.node().clone()))
    }
    pub fn SetMask(&self, b: &impl Interface) -> Result<()> {
        set!(self, Data::Brush(Brush::Mask { mask, .. }) => *mask = Some(b.node().clone()))
    }
}
impl CompositionEffectBrush {
    pub fn SetSourceParameter(&self, _: &HSTRING, b: &impl Interface) -> Result<()> {
        set!(self, Data::Brush(Brush::Effect { source, .. }) => *source = Some(b.node().clone()))
    }
}
impl DropShadow {
    pub fn SetMask(&self, b: &impl Interface) -> Result<()> {
        set!(self, Data::Shadow { mask, .. } => *mask = Some(b.node().clone()))
    }
    pub fn SetBlurRadius(&self, v: f32) -> Result<()> {
        set!(self, Data::Shadow { blur, .. } => *blur = v)
    }
    pub fn SetOffset(&self, v: Vector3) -> Result<()> {
        set!(self, Data::Shadow { offset, .. } => *offset = v)
    }
    pub fn SetOpacity(&self, v: f32) -> Result<()> {
        set!(self, Data::Shadow { opacity, .. } => *opacity = v)
    }
}

impl ScalarKeyFrameAnimation {
    pub fn InsertKeyFrame(&self, t: f32, v: f32) -> Result<()> {
        set!(self, Data::Keys { keys, .. } => keys.push((t, v, Curve::Bezier([0.42, 0.0, 0.58, 1.0]))))
    }
    pub fn InsertKeyFrameWithEasingFunction(&self, t: f32, v: f32, e: &impl Interface) -> Result<()> {
        let curve = if let Data::Ease(c) = &*e.node().data() { *c } else { Curve::Linear };
        set!(self, Data::Keys { keys, .. } => keys.push((t, v, curve)))
    }
    pub fn SetDuration(&self, t: TimeSpan) -> Result<()> {
        set!(self, Data::Keys { time, .. } => *time = t)
    }
    pub fn SetDelayTime(&self, t: TimeSpan) -> Result<()> {
        set!(self, Data::Keys { delay, .. } => *delay = t)
    }
    pub fn SetDelayBehavior(&self, _: AnimationDelayBehavior) -> Result<()> {
        Ok(())
    }
    pub fn SetIterationBehavior(&self, b: AnimationIterationBehavior) -> Result<()> {
        set!(self, Data::Keys { forever, .. } => *forever = b == AnimationIterationBehavior::Forever)
    }
}
impl SpringScalarNaturalMotionAnimation {
    pub fn SetDampingRatio(&self, v: f32) -> Result<()> {
        set!(self, Data::Spring { zeta, .. } => *zeta = v)
    }
    pub fn SetPeriod(&self, t: TimeSpan) -> Result<()> {
        set!(self, Data::Spring { period, .. } => *period = t)
    }
    pub fn SetDelayTime(&self, t: TimeSpan) -> Result<()> {
        set!(self, Data::Spring { delay, .. } => *delay = t)
    }
    pub fn SetDelayBehavior(&self, _: AnimationDelayBehavior) -> Result<()> {
        Ok(())
    }
    pub fn SetInitialValue(&self, v: &IReference<f32>) -> Result<()> {
        set!(self, Data::Spring { from, .. } => *from = Some(v.0))
    }
    pub fn SetFinalValue(&self, v: &IReference<f32>) -> Result<()> {
        set!(self, Data::Spring { to, .. } => *to = v.0)
    }
    pub fn SetInitialVelocity(&self, v: f32) -> Result<()> {
        set!(self, Data::Spring { speed, .. } => *speed = Some(v))
    }
}
impl ExpressionAnimation {
    pub fn SetReferenceParameter(&self, name: &HSTRING, o: &impl Interface) -> Result<()> {
        set!(self, Data::Formula { params, .. } => params.push((name.to_string(), Param::Node(o.node().clone()))))
    }
    pub fn SetScalarParameter(&self, name: &HSTRING, v: f32) -> Result<()> {
        set!(self, Data::Formula { params, .. } => params.push((name.to_string(), Param::Num(v))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h;
    fn span(ms: i64) -> TimeSpan {
        TimeSpan { Duration: ms * 10_000 }
    }
    fn later(v: &impl Interface, i: usize, ms: u64) -> (f32, Option<Duration>) {
        let now = Instant::now() + Duration::from_millis(ms);
        let c = Clock::at(now);
        (v.node().get(i, &c), c.next().map(|n| n - now))
    }
    #[test]
    fn a_formula_follows_what_it_names() {
        let c = Compositor::new().unwrap();
        let p = c.CreatePropertySet().unwrap();
        p.InsertScalar(h!("w"), 10.0).unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let e = c.CreateExpressionAnimationWithExpression(h!("Vector3(g.w / 2, this.Target.Size.X * k, 0)")).unwrap();
        e.SetReferenceParameter(h!("g"), &p).unwrap();
        e.SetScalarParameter(h!("k"), 3.0).unwrap();
        v.StartAnimation(h!("Offset"), &e).unwrap();
        v.SetSize(Vector2 { X: 7.0, Y: 0.0 }).unwrap();
        assert_eq!((later(&v, at::X, 0), later(&v, at::Y, 0)), ((5.0, None), (21.0, None)));
        p.InsertScalar(h!("w"), 20.0).unwrap();
        assert_eq!(later(&v, at::X, 0).0, 10.0);
        assert!(v.StartAnimation(h!("Nothing"), &e).is_err());
    }
    #[test]
    fn a_spring_goes_on_from_where_it_is() {
        let c = Compositor::new().unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let go = |to: f32| {
            let a = c.CreateSpringScalarAnimation().unwrap();
            a.SetDampingRatio(0.8).unwrap();
            a.SetPeriod(span(50)).unwrap();
            a.SetFinalValue(&IReference(to)).unwrap();
            v.StartAnimation(h!("Offset.X"), &a).unwrap();
        };
        go(100.0);
        let (x, next) = later(&v, at::X, 60);
        assert!(x > 20.0 && x < 90.0 && next == Some(Duration::ZERO), "{x}");
        assert_eq!(later(&v, at::X, 5000), (100.0, None));
        std::thread::sleep(Duration::from_millis(60));
        let before = later(&v, at::X, 0).0;
        go(0.0);
        // It still moves on for a moment before it turns round.
        assert!(later(&v, at::X, 5).0 > before - 2.0);
        assert_eq!(later(&v, at::X, 5000).0, 0.0);
    }
    #[test]
    fn the_end_of_a_movement_is_not_painted_for_ever() {
        let c = Compositor::new().unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let a = c.CreateSpringScalarAnimation().unwrap();
        a.SetDampingRatio(1.0).unwrap();
        a.SetPeriod(span(50)).unwrap();
        a.SetFinalValue(&IReference(600.3)).unwrap();
        v.StartAnimation(h!("Offset.X"), &a).unwrap();
        let x: Vec<f32> = (0..120).map(|i| later(&v, at::X, i * 16).0).collect();
        let new = |r: std::ops::Range<usize>| x[r].windows(2).filter(|w| w[0] != w[1]).count();
        assert!(new(0..20) == 19 && new(20..120) < 30, "{x:?}");
        // It ends exactly where it should, and gets there without a jump.
        assert_eq!(later(&v, at::X, 1500), (600.3, None));
        assert!(x[20..].windows(2).all(|w| (w[1] - w[0]).abs() < 12.0) && x[40..].windows(2).all(|w| (w[1] - w[0]).abs() < 0.2), "{x:?}");
    }
    #[test]
    fn nothing_happens_between_the_steps_of_a_caret() {
        let c = Compositor::new().unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let a = c.CreateScalarKeyFrameAnimation().unwrap();
        let step = c.CreateStepEasingFunctionWithStepCount(1).unwrap();
        a.InsertKeyFrame(0.0, 1.0).unwrap();
        a.InsertKeyFrameWithEasingFunction(0.5, 0.0, &step).unwrap();
        a.InsertKeyFrameWithEasingFunction(1.0, 1.0, &step).unwrap();
        a.SetDuration(span(1000)).unwrap();
        a.SetIterationBehavior(AnimationIterationBehavior::Forever).unwrap();
        v.StartAnimation(h!("Opacity"), &a).unwrap();
        let (on, next) = later(&v, at::OPACITY, 100);
        assert!(on == 1.0 && next.unwrap() > Duration::from_millis(350));
        let (off, next) = later(&v, at::OPACITY, 600);
        assert!(off == 0.0 && next.unwrap() > Duration::from_millis(350));
        assert_eq!(later(&v, at::OPACITY, 1100).0, 1.0);
    }
    #[test]
    fn delays_hold_the_first_value_and_keys_end_on_the_last() {
        let c = Compositor::new().unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let a = c.CreateScalarKeyFrameAnimation().unwrap();
        a.InsertKeyFrame(0.0, 0.2).unwrap();
        a.InsertKeyFrame(1.0, 0.8).unwrap();
        a.SetDuration(span(100)).unwrap();
        a.SetDelayTime(span(200)).unwrap();
        v.StartAnimation(h!("Opacity"), &a).unwrap();
        assert_eq!(later(&v, at::OPACITY, 50).0, 0.2);
        assert!((later(&v, at::OPACITY, 250).0 - 0.5).abs() < 0.05);
        assert_eq!(later(&v, at::OPACITY, 400), (0.8, None));
    }
    #[test]
    fn a_new_picture_forgets_the_numbers_of_the_last_one() {
        let c = Compositor::new().unwrap();
        let v = c.CreateSpriteVisual().unwrap();
        let a = c.CreateScalarKeyFrameAnimation().unwrap();
        a.InsertKeyFrame(0.0, 0.0).unwrap();
        a.InsertKeyFrame(1.0, 1.0).unwrap();
        a.SetDuration(span(10_000)).unwrap();
        v.StartAnimation(h!("Opacity"), &a).unwrap();
        let now = Instant::now();
        let at = |s: u64| {
            let clock = Clock::picture(now + Duration::from_secs(s));
            let first = v.node().get(at::OPACITY, &clock);
            assert_eq!(first, v.node().get(at::OPACITY, &clock));
            first
        };
        assert!(at(2) < at(4) && at(4) < at(8));
        // What was set by hand counts at once.
        v.SetOpacity(0.25).unwrap();
        assert_eq!(at(9), 0.25);
        // A formula over something at rest is kept, but not when that changes or begins to move.
        let e = c.CreateExpressionAnimationWithExpression(h!("v.Opacity * 2")).unwrap();
        e.SetReferenceParameter(h!("v"), &v).unwrap();
        let w = c.CreateSpriteVisual().unwrap();
        w.StartAnimation(h!("Opacity"), &e).unwrap();
        let twice = |s: u64| w.node().get(at::OPACITY, &Clock::picture(now + Duration::from_secs(s)));
        assert_eq!((twice(9), twice(10)), (0.5, 0.5));
        v.SetOpacity(0.5).unwrap();
        assert_eq!(twice(11), 1.0);
        v.StartAnimation(h!("Opacity"), &a).unwrap();
        assert!(twice(2) < twice(4) && twice(4) < twice(8));
    }
    #[test]
    fn a_visual_hangs_in_one_place() {
        let c = Compositor::new().unwrap();
        let (a, b, v) = (c.CreateContainerVisual().unwrap(), c.CreateContainerVisual().unwrap(), c.CreateSpriteVisual().unwrap());
        a.Children().unwrap().InsertAtTop(&v).unwrap();
        assert!(b.Children().unwrap().InsertAtTop(&v).is_err());
        assert!(v.Children().unwrap().InsertAtTop(&a).is_err());
        a.Children().unwrap().Remove(&v).unwrap();
        b.Children().unwrap().InsertAtTop(&v).unwrap();
        assert!(v.cast::<ShapeVisual>().is_err() && v.cast::<Visual>().is_ok());
    }
}
