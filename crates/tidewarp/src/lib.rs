//! A MilkDrop-format music visualizer engine.
//!
//! The host stays in control: the engine opens no window, reads no files, owns no
//! audio device and keeps no clock. The host passes in preset text, audio samples
//! and the time, and gets pixels back in a buffer it owns.

mod audio;
mod canvas;
mod comfort;
mod composite;
mod custom_shape;
mod custom_wave;
mod decor;
mod eel;
mod engine;
mod equations;
mod preset;
pub mod presets;
mod raster;
mod vars;
mod warp;
mod waves;

pub use comfort::ComfortMode;
pub use engine::{Config, Engine, Error, FrameInfo, PresetId, STEP_SECONDS, Transition};
pub use preset::ParseError;
