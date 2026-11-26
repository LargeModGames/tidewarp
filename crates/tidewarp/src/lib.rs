//! A MilkDrop-format music visualizer engine.
//!
//! The host stays in control: the engine opens no window, reads no files, owns no
//! audio device and keeps no clock. The host passes in preset text, audio samples
//! and the time, and gets pixels back in a buffer it owns.
