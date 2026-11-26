# Changelog

All notable changes to this project are documented in this file. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-11-26

### Added

- `Engine`: loads `.milk` preset text, takes interleaved PCM at any sample rate, and
  renders RGBA into a buffer the host owns, at a fixed 30 simulation steps per second.
  `unload_preset` frees a preset, `current_preset` names the one playing, and images
  are limited to `MAX_SIDE` pixels per side.
- The preset format: settings, init, per-frame and per-vertex code, up to four custom
  waves and four custom shapes.
- The EEL expression language, including `megabuf`, `gmegabuf`, `reg00`-`reg99`, `loop`
  and `while`, with limits that stop runaway code.
- A CPU renderer: warp mesh and feedback, eight built-in waveforms, custom waves,
  instanced and textured custom shapes, borders, motion vectors, video echo, gamma and
  the color filters.
- Blends between presets.
- Comfort modes `Off`, `Standard` and `Calm`: caps on motion speed, a flash limiter,
  and in Calm mode lower peak brightness and blends of at least five seconds.
- Six built-in presets under CC0 in `presets::ALL`.
- A terminal example that plays the built-in presets with a synthetic beat or piped
  audio.

### Not yet supported

- Presets with pixel shaders. They fail to load with `Error::NeedsShaders` unless
  `Config::allow_shader_presets` is set.

[Unreleased]: https://github.com/LargeModGames/tidewarp/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/LargeModGames/tidewarp/releases/tag/v0.1.0
