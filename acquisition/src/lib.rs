//! Portable, full-resolution oscilloscope frames.
mod frame;
mod simulator;
mod source;
mod stream;
pub mod trigger;

pub use frame::*;
pub use simulator::Simulator;
pub use source::*;
pub use stream::*;
