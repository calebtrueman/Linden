//! How long the frames of an animation take: a panel of glass grows out of the bar, with a shadow, a rim and pictures.
//! Once with the graphics card and once with the processor, and how much the two differ. On Windows the system
//! paints, so there is nothing to measure.
//! `cargo run --release -p smooth-compose --example frames`
#[cfg(not(windows))]
mod linux;

fn main() {
    #[cfg(not(windows))]
    linux::main().unwrap();
}
