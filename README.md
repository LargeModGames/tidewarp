# tidewarp

A music visualizer engine in Rust that plays MilkDrop-format (`.milk`) presets,
including MilkDrop 2 presets with pixel shaders.

tidewarp draws into a pixel buffer that you own. It opens no window, reads no files
and owns no audio device, so it fits inside a terminal UI, a GUI or a web page.

> **Photosensitivity warning.** MilkDrop presets can contain flashing lights and fast
> patterns. If you show them to other people, tell them so, and offer
> `ComfortMode::Photosensitive`. That mode reduces flashing; it cannot promise that no
> image triggers a reaction.

## Try it

```sh
cargo run --release --example terminal
cargo run --release --example terminal -- --photosensitive --size 120x40
```

The example draws the built-in presets in a truecolor terminal and plays a
synthetic beat. To use real music, pipe raw audio into it:

```sh
ffmpeg -re -i song.mp3 -f f32le -ac 2 -ar 44100 - | cargo run --release --example terminal -- --stdin
```

To see shader presets, render a grid of presets from a folder into one PNG
(this needs the `gpu` feature):

```sh
cargo run --release --features gpu --example contact_sheet -- path/to/presets sheet.png
```

## Use it

```rust
use tidewarp::{ComfortMode, Config, Engine, Transition, presets};

let mut engine = Engine::new(Config {
    width: 320,
    height: 180,
    comfort: ComfortMode::Off,
    ..Config::default()
});
let id = engine.load_preset(presets::ALL[0].text)?;
engine.switch_to(id, Transition::Blend(3.0))?;

let mut rgba = vec![0u8; 320 * 180 * 4];
// For each frame: push the audio you have, then render.
engine.push_pcm(&samples, 2, 44_100);
let info = engine.render_into(seconds_since_start, &mut rgba, 320 * 4)?;
```

- The simulation runs at a fixed 60 steps per second, whatever your frame rate.
- `push_pcm` takes interleaved `f32` samples at any sample rate.
- `load_preset` takes the text of a `.milk` file. Reading files is up to you.

### Shader presets on the GPU

Most MilkDrop 2 presets have warp and composite pixel shaders. With the `gpu` cargo
feature, `Engine::with_gpu` renders them with [wgpu](https://wgpu.rs) and reads the
image back into your buffer:

```toml
tidewarp = { version = "0.2", features = ["gpu"] }
```

```rust
let mut engine = Engine::with_gpu(Config::default())?;
println!("rendering on {}", engine.gpu_name().unwrap_or("?"));
```

The shaders are translated from HLSL to WGSL at load time by
[wgslift](https://github.com/LargeModGames/wgslift). Without the `gpu` feature the
engine renders on the CPU and needs no graphics stack; shader presets then fail to
load with `Error::NeedsShaders`, or render without their shaders when
`Config::allow_shader_presets` is set. On a GPU engine, a preset whose shader does not
translate fails with `Error::Shader`, or renders without its shaders when that flag is set.

Preset shaders run with a budget of 1024 loop passes per pixel, so a loop that never
ends cannot hang the GPU. When the GPU device is lost or a GPU operation fails,
`render_into` returns `Error::Gpu`; make a new engine then, or fall back to
`Engine::new`.

## What works

- The `.milk` format: settings, per-frame, per-vertex and init code.
- The EEL expression language with `megabuf`, `gmegabuf`, `loop` and `while`.
- The warp mesh and feedback, the eight built-in waveforms, and custom waves and shapes
  (instanced and textured).
- Borders, motion vectors, video echo, gamma and the color filters.
- Warp and composite shaders, with the blur levels, noise textures and the per-frame
  shader values (feature `gpu`), and MilkDrop 3's `get_fft(pos)` and `get_fft_hz(freq)`
  with the `FFTAttack` and `FFTDecay` keys.
- Blends between presets.
- `ComfortMode::Off` (the default: presets as written) and
  `ComfortMode::Photosensitive` (slow brightness changes, dimmed peaks, slow blends).

tidewarp is its own implementation, not a port. Its behaviour is checked against
MilkDrop 2 by comparing rendered output; most presets look the same, some details
(the `warp` wobble, disk textures) still differ.

## Presets

tidewarp ships nine presets of its own, under CC0:

- six in `tidewarp::presets::ALL`, which every engine plays;
- three in `tidewarp::presets::SHADER` (Tidewarp Sunrise, Tidewarp Lasers and Tidewarp
  Dancer), which need `Engine::with_gpu`. Each kick moves the whole scene, and each
  lead note between the kicks draws its own beam, fan or ring of petals, placed and
  colored by the note's pitch through `get_fft`.

No third-party preset pack has a licence that permits redistribution, so load your own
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
