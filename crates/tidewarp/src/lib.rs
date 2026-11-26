//! A MilkDrop-format music visualizer engine.
//!
//! The host stays in control: the engine opens no window, reads no files, owns no
//! audio device and keeps no clock. The host passes in preset text, audio samples
//! and the time, and gets pixels back in a buffer it owns.

// The modules are connected to the public API in the engine step; until then
// most of their items are unused.
#![allow(dead_code)]

mod audio;
mod canvas;
mod composite;
mod custom_shape;
mod custom_wave;
mod decor;
mod eel;
mod equations;
mod preset;
mod raster;
mod vars;
mod warp;
mod waves;

pub use preset::ParseError;
