//! A MilkDrop-format music visualizer engine.
//!
//! The host stays in control: the engine opens no window, reads no files, owns no
//! audio device and keeps no clock. The host passes in preset text, audio samples
//! and the time, and gets pixels back in a buffer it owns.
//!
//! With the `gpu` feature, `Engine::with_gpu` renders on the GPU and plays presets with
//! pixel shaders.
//!
//! ```
//! use tidewarp::{ComfortMode, Config, Engine, Transition, presets};
//!
//! let mut engine = Engine::new(Config {
//!     width: 64,
//!     height: 36,
//!     comfort: ComfortMode::Photosensitive,
//!     ..Config::default()
//! });
//! let id = engine.load_preset(presets::ALL[0].text)?;
//! engine.switch_to(id, Transition::Cut)?;
//!
//! let mut rgba = vec![0u8; 64 * 36 * 4];
//! for frame in 0..30 {
//!     let samples: Vec<f32> = (0..2940).map(|i| ((frame * 1470 + i / 2) as f32 * 0.02).sin() * 0.5).collect();
//!     engine.push_pcm(&samples, 2, 44_100);
//!     engine.render_into(f64::from(frame) / 30.0, &mut rgba, 64 * 4)?;
//! }
//! # Ok::<(), tidewarp::Error>(())
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod audio;
// Until the engine mixes double presets.
#[allow(dead_code)]
mod blend;
mod canvas;
mod comfort;
mod composite;
mod custom_shape;
mod custom_wave;
mod decor;
mod draw;
mod eel;
mod engine;
mod equations;
#[cfg(feature = "gpu")]
mod gpu;
#[cfg(feature = "gpu")]
mod gpu_run;
#[allow(dead_code)]
mod milk2;
mod preset;
pub mod presets;
mod raster;
#[cfg(feature = "gpu")]
mod shader;
#[cfg(feature = "textures")]
mod texture_folder;
mod textures;
mod vars;
mod warp;
mod waves;

pub use comfort::ComfortMode;
pub use engine::{Config, Engine, Error, FrameInfo, MAX_SIDE, PresetId, STEP_SECONDS, Transition};
pub use preset::ParseError;
#[cfg(feature = "textures")]
pub use texture_folder::TextureFolder;
pub use textures::TextureImage;
