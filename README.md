# tidewarp

A music visualizer engine in Rust that plays MilkDrop-format (`.milk`) presets.

tidewarp draws into a pixel buffer that you own. It opens no window, reads no files
and owns no audio device, so it fits inside a terminal UI, a GUI or a web page.

It also has a Calm mode that limits fast motion and flashes, for people who get
motion sickness from classic visualizers.

## Status

Early development. Nothing is published yet.

The first version plays MilkDrop 1 presets (presets without shaders) on the CPU.
Shader presets and a GPU renderer come later.

## Presets

tidewarp ships only its own presets, under CC0. No third-party preset pack has a
licence that permits redistribution, so you load your own preset files.

tidewarp is not affiliated with Nullsoft, Winamp or the authors of MilkDrop.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual
licensed as above, without any additional terms or conditions.
