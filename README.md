# tidewarp

A music visualizer engine in Rust that plays MilkDrop-format (`.milk`) presets.

tidewarp draws into a pixel buffer that you own. It opens no window, reads no files
and owns no audio device, so it fits inside a terminal UI, a GUI or a web page.

It also has a Calm mode that limits fast motion and flashes, for people who get
motion sickness from classic visualizers.

## Try it

```sh
cargo run --release --example terminal
cargo run --release --example terminal -- --calm --size 120x40
```

The example draws the built-in presets in a truecolor terminal and plays a
synthetic beat. To use real music, pipe raw audio into it:

```sh
ffmpeg -re -i song.mp3 -f f32le -ac 2 -ar 44100 - | cargo run --release --example terminal -- --stdin
```

## Use it

```rust
use tidewarp::{ComfortMode, Config, Engine, Transition, presets};

let mut engine = Engine::new(Config {
    width: 320,
    height: 180,
    comfort: ComfortMode::Calm,
    ..Config::default()
});
let id = engine.load_preset(presets::ALL[0].text)?;
engine.switch_to(id, Transition::Blend(3.0))?;

let mut rgba = vec![0u8; 320 * 180 * 4];
// For each frame: push the audio you have, then render.
engine.push_pcm(&samples, 2, 44_100);
let info = engine.render_into(seconds_since_start, &mut rgba, 320 * 4)?;
```

- The simulation runs at a fixed 30 steps per second, whatever your frame rate.
- `push_pcm` takes interleaved `f32` samples at any sample rate.
- `load_preset` takes the text of a `.milk` file. Reading files is up to you.

## What works

- The `.milk` format: settings, per-frame, per-vertex and init code.
- The EEL expression language with `megabuf`, `gmegabuf`, `loop` and `while`.
- The warp mesh and feedback, the eight built-in waveforms, and custom waves and shapes
  (instanced and textured).
- Borders, motion vectors, video echo, gamma and the color filters.
- Blends between presets.
- Comfort modes: `Off`, `Standard` (the default) and `Calm`.

Presets with pixel shaders (most MilkDrop 2 presets) are not supported yet. By default
they fail to load with `Error::NeedsShaders`. Set `Config::allow_shader_presets` to
render them without their shaders.

tidewarp is its own implementation, not a port. Motion and waveform details are close
to MilkDrop, not identical to it.

## Presets

tidewarp ships six presets of its own (`tidewarp::presets::ALL`), under CC0. No
third-party preset pack has a licence that permits redistribution, so load your own
preset files for more.

tidewarp is not affiliated with Nullsoft, Winamp or the authors of MilkDrop.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual
licensed as above, without any additional terms or conditions.
