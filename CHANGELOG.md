# Changelog

All notable changes to this project are documented in this file. The format is based
on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.4.5] - 2026-12-09

### Fixed

- tidewarp: engines that start on the GPU at the same time open their devices one after
  the other. On some drivers, threads that created devices at the same time did not
  return, so a host with one engine for each thread or monitor stopped at the start.

## [0.4.4] - 2026-12-04

### Added

- tidewarp: the module `audio` is public, so a host that draws its own pictures can use
  the analysis alone. `Audio` takes samples and gives the band `Levels`, the 512 log bins
  of `get_fft` and the waveform; `FftSmoothing` smooths the bins.

## [0.4.3] - 2026-12-01

### Added

- tidewarp: the `shader_source` example prints the HLSL that tidewarp gives wgslift for
  the warp or comp shader of a preset, as one file for the wgslift CLI or playground.
  `--wgsl` prints the WGSL that tidewarp makes.

### Changed

- tidewarp: the `gpu` feature uses wgslift 0.2. Shaders with these items now translate
  correctly: shifts, `0xFFFFFFFF`, `?:` on vectors, named constants in array sizes,
  `case` blocks in braces, sampler arrays, and a `static` value that calls a function.
  wgslift also adds `refract`, `faceforward`, `ldexp`, `frexp`, `rcp` and `mad`, and the
  WGSL is smaller.

## [0.4.2] - 2026-11-30

### Added

- tidewarp-term: `kitty::FileFrames` sends Kitty frames as temporary files (`t=t`) in
  `/dev/shm`, or the system temp folder, that the terminal reads and deletes, so the
  pixels do not pass through the terminal stream. `FileFrames::query` asks if the
  terminal can read them; over ssh it cannot, and `kitty::encode` stays the way.
  Files that the terminal did not read are removed when the sender drops, and files
  older than 10 seconds from a killed run when the next sender starts.

### Changed

- tidewarp-term: `fit` gives Kitty a budget of 400,000 pixels (`KITTY_MAX_PIXELS`).
  Sixel keeps 100,000 (`MAX_PIXELS`). Kitty scales the image smoothly in full color, so
  a large window shows the extra detail: a 1140x1005 pixel area renders at 570x495
  instead of 285x251.

## [0.4.1] - 2026-11-30

### Fixed

- Custom waves are aspect-corrected as in MilkDrop: the offset from the center along
  the shorter side is stretched by long/short, so a circle of radius 0.3 is round and a
  line at y = 0.25 on a 16:9 canvas sits near the bottom edge.
- One-pixel lines and dots (waves, shape borders, motion vectors) keep full brightness
  on small canvases, as in MilkDrop. Before, they were dimmed below a shorter side of
  360 px, down to a quarter.
- The long-term audio average counts a silent start and keeps falling through silence,
  as in MilkDrop, so music after a silent start or a pause reads loud for some seconds
  instead of flat at once.
- tidewarp-term: the Sixel encoder gives a frame with no more distinct colors than
  registers those colors exactly. A 125-color test pattern now decodes with no pixel
  off by more than 1; before, 7% of the pixels were off, by up to 157.
- tidewarp-term: the Sixel palette starts from the last frame's palette (k-means over a
  6-bit histogram), and registers that round to the same color are merged. On 9
  presets, the pixels that flicker in still areas fell from 8.9% to 6.1%.
- tidewarp-term: an ordered dither between the two registers nearest to each pixel
  keeps smooth gradients free of contour bands. Frames are 6% smaller on average.
  Encoding takes 3.3 ms instead of 2.3 ms at 400x228, and an `Encoder` holds about
  9 MB.

## [0.4.0] - 2026-11-29

### Added

- `contact_sheet <folder> - --cells DIR` writes only the cell images and no grid, so a
  run over hundreds of presets at a large cell size does not build one huge PNG.
- Ten more blend patterns that MilkDrop 3 knows: `BlendPattern::Checkerboard`,
  `Bubbles`, `Stars2`, `Cisor`, `Wave`, `LinesHorizontal`, `Clock`, `Nuclear`, `Cross`
  and `Cross2`. A `.milk2` file with one of these names no longer mixes evenly, and
  `BlendPattern::ALL` has 30 entries.

### Changed

- The blend patterns of double presets and of `Transition::Pattern` look as in
  MilkDrop 3. Every pattern is measured on captures of MilkDrop 3.37 with a black and a
  white preset; before, the shapes were guessed from the pattern names. On 344 probe
  doubles the mean difference to MilkDrop 3 fell from 38% to 1% of the full range.
  - The weight of the second preset is set at the 32 by 24 vertices of the mesh that
    MilkDrop 3 mixes on and runs straight between them, so edges are soft and wide and
    thin shapes show the mesh, as they do there.
  - `blending_progress` moves a soft edge and no hard threshold: a wipe that covered
    23% of the image at progress 0.25 now covers 8%, as in MilkDrop 3.
  - `blending_direction` turns only `cercle`, `triangle`, `patches` and `corner`
    around. The other patterns ignore it, and so does `inward` of `Transition::Pattern`.
  - `random_1` and `random_2` set the width of the soft edge of most patterns.
    `random_1` is also the angle of `side` and the number of stripes of
    `linesvertical`, and `random_2` no longer does nothing for `side`.
  - `horizontal` brings the second preset in from the top and `vertical` from the right,
    in both directions. `side` at `random_1=0` starts on the right.
  - `zoom` is an even mix. `triangle` is a diamond, `stars` five rays, `donuts` one
    ring, `patches` soft blobs, `arrow` a round tip from the right, and `corner` a
    circle around a point in the lower left. The snails are soft spirals that show only
    near progress 0.5.
  - A plasma is a few large lobes that the five randoms shape, and it is flat when all
    five are 0.5. Each random adds a field that is stored as MilkDrop 3 has it at the
    mesh vertices. `plasma3` is measured in part only and drawn like `plasma2`.
  - `random_1` moves the `bubbles` sideways, one whole turn every 0.063; `random_3` and
    `random_4` move them a little.
  - The patterns follow the shape of the image as in MilkDrop 3, measured in 16:9, 4:3,
    8:3, square and upright windows. Round shapes stay round, `checkerboard`, `bubbles`
    and `side` count from a corner or an edge of the image, and a plasma with `random_2`
    off 0.5 changes with the shape. MilkDrop 3 measures both sides of the image rounded
    up to a multiple of 16, and tidewarp does the same: a 640x360 image counts as
    640x368. One difference is kept: in an upright image MilkDrop 3 moves `vertical`,
    `horizontal`, `curtain` and `side` off the middle, and tidewarp leaves them there.

### Fixed

- A custom shape has its first corner at `ang` plus 45 degrees, and a larger `ang`
  turns it clockwise, as in MilkDrop. A square with `ang = 0` stood on a corner and a
  triangle was turned about 30 degrees.
- Wave modes 6 and 7 draw level lines that `wave_mystery` turns (1 is a quarter turn)
  and `wave_x` moves up or down, as in MilkDrop. Mode 7 puts its two lines `wave_y`
  squared apart, the left channel on top. Both modes drew upright lines.
- `hue_shader` gives each screen corner its own slowly changing color, near white with
  the largest channel at 1, blended across the screen, as in MilkDrop. It was a
  saturated rainbow ramp, so `pow(hue_shader, 8)` came out far too dark.
- Motion vectors sit where MilkDrop puts them: `floor(n)` per axis, offset by `mv_dx`
  and `mv_dy`, with the ones off screen left out, and each shows the motion of the
  point mirrored top to bottom, as in MilkDrop. A 4 by 3 grid draws 3 by 2.
- `bass`, `mid` and `treb` move like MilkDrop's: each follows the frequency-weighted
  amplitude of its band in the newest frame of sound, so `mid` and `treb` jump on
  hi-hats, and a level can reach 32. The `_att` levels close 80 % of the gap to a higher
  level per 1/30 s and 50 % of the gap to a lower one, at any frame rate.
- `bModWaveAlphaByVolume` multiplies the wave's alpha by `(volume - fModWaveAlphaStart)
  / (fModWaveAlphaEnd - fModWaveAlphaStart)` with no cap at 1, as in MilkDrop: a loud
  frame draws a faint wave (`fWaveAlpha` 0.1) at up to full strength, and an end below
  the start fades the wave as the sound gets louder. The factor stopped at 1, which
  left such presets nearly black.
- `zoom` zooms about the screen center whatever `cx` and `cy` say, as in MilkDrop. Only
  `rot`, `sx` and `sy` turn and stretch about `(cx, cy)`, and the offsets of `cx`, `cy`,
  `dx` and `dy` are measured in units of the longer side of the screen.
- The built-in warp effect (`warp`, `fWarpScale`, `fWarpAnimSpeed`) moves the image as
  far and along the same drifting waves as in MilkDrop. It moved it about seven times
  too little, along slow waves.
- `fZoomExponent` bends the zoom as in MilkDrop: the zoom is raised to
  `zoomexp^(2 rad - 1)`.
- `fZoomExponent` and `zoomexp` have no limit, as in MilkDrop: the power the zoom is
  raised to was capped at 8, which showed with an exponent near 0 or above about 10. An
  exponent of 0 pulls a disc of `rad` 0.5 into the center point and leaves the rest
  still. A negative exponent fills the warped image with the color of the frame
  corners unless `zoom` is 1; it was read as its positive value.
- Per-vertex code sees MilkDrop's `x`, `y`, `rad` and `ang`: `x` and `y` are measured in
  units of the longer side around the center, `rad` is 1 at the middle of the two
  short edges, and `ang` runs from -pi to pi.
- A warp shader sees the same `rad` and `ang` as per-vertex code, and a comp shader sees
  MilkDrop's own pair: a `rad` of 1 at the screen corners and an `ang` that runs
  clockwise from 0 to 2 pi. Both are round on any screen shape. They were stretched
  with the screen, so a shader's circle came out as an oval, and the jump of `ang`
  drew a streak across half the screen.


## [0.3.1] - 2026-11-28

### Changed

- The `preset_sweep` example plays each preset on a fresh engine at 1280x720, so a
  preset is judged the same whatever ran before it, at a size where effects measured in
  pixels look as they do in MilkDrop.

### Fixed

- A GPU frame that does not finish within two seconds makes `render_into` return
  `Error::Gpu` instead of blocking forever.
- A frame read back from the GPU no longer fails when another thread polls the same
  device.
- The old `bMotionVectorsOn=1` key shows the motion vectors, as in MilkDrop. A preset
  that also sets `mv_a` keeps its `mv_a`.
- A motion vector with `mv_l = 1` reaches where its point was one frame before, as in
  MilkDrop. It was four times as long.
- `rand(x)` returns a real number from 0 up to `x` rounded down, or up to 1 when that
  is less than 1, as in MilkDrop. It returned an integer.
- A custom shape that needs more pixels than the shape budget leaves part of the budget
  to the shapes after it, so they still show. It could use all of it, which left
  presets such as Nivush - Crazy Diamonds black.
- A custom shape with a negative `rad` is drawn mirrored through its center, as in
  MilkDrop. It did not show.
- A `decay` above 1 wraps around like an 8-bit color, as in MilkDrop, so `fDecay=1.5`
  fades fast. It was held at 1, which kept every trail.

## [0.3.0] - 2026-11-28

### Added

- `TextureFolder` (feature `textures`): finds the JPEG, PNG and TGA files under some
  folders by file stem and adds the textures a preset needs with `add_needed`.
- The `preset_sweep` example plays every preset under some folders and reports load
  errors, panics, render errors, black or frozen images and slow frames, as a CSV and
  grouped by message.
- MilkDrop 3 double presets: `Engine::load_preset` reads the text of a `.milk2` file
  and gives one id. Both presets run and mix through the blend pattern of the file, at
  its progress and direction; the 20 patterns that the MilkDrop 3 preset files use are
  known, and another name mixes evenly. `textures_needed` lists the textures of both
  presets. A half that does not load fails the whole double, and the error names the
  half. `ParseError::BrokenDouble` reports missing or misplaced
  `[PRESETn_BEGIN]` and `[PRESETn_END]` lines.
- `Transition::Pattern` changes presets through a blend pattern, and `BlendPattern`
  names the patterns (`ALL`, `name`, `from_name`). In `ComfortMode::Photosensitive` it
  is a cross-fade of at least five seconds.
- MilkDrop 3 sprites (feature `gpu`): the `[SPRITE1_BEGIN]` blocks of `.milk` and
  `.milk2` files, with their code, the blend modes 0 to 10, the color key, layer 0 over
  the finished picture and higher layers in the preset's own image.
  `textures_needed` lists the sprite images by file stem, and a sprite is drawn once
  its image is added.
- The `contact_sheet` and `preset_sweep` examples also read `.milk2` files.
- `Engine::skipped` lists the statements that `load_preset` left out of a preset, as
  `Skipped` values with the block, the code and the error message.

### Changed

- **Breaking:** `load_preset` loads a preset whose code has statements that do not
  compile, where it returned `Error::Code`. Each block keeps the statements that
  compile; a statement over several lines that does not compile keeps the lines that
  compile alone. A block that only compiles with its lines run together, such as a
  name split over two lines, loads that way also when another block has a bad
  statement. The code also reads a lone `.` as 0, a C suffix after a number (`0.99l`),
  `\\` comments, `_aboeq` with the other underscore comparisons, and an assignment to a
  number (`0 = x`) as the value of `x`.

- **Breaking:** `Transition` is `#[non_exhaustive]`, so a `match` on it needs a
  wildcard arm.
- A GPU engine waits for the GPU once per frame: a blend between two presets is mixed
  on the GPU before the one readback, where it read back each preset before.

### Fixed

- A `.milk2` file loaded as a preset with almost no settings.
- A `.milk` file with a sprite block lost the settings after that block.
- A negative `zoom` mirrors the image through the centre, as `zoom=-1` presets expect,
  instead of clamping it to almost zero.
- `bass`, `mid` and `treb` average near 1 from the first seconds. Music that started on
  a beat held them near 0.4 for seconds, so presets that add up `bass` went the wrong way.

## [0.2.1] - 2026-11-27

### Added

- The `tidewarp-term` crate, released as 0.2.1 with the workspace version: a Kitty
  encoder and a Sixel encoder with a median-cut palette per frame and tall pixels
  through the aspect ratio, and `fit` for the render size of a cell area.
- Disk textures:
  - `Engine::set_texture_names`, `Engine::textures_needed`, `Engine::add_texture` and
    `Engine::remove_texture`, with `TextureImage` and `Error::Texture`.
  - Shaders on the GPU sample the added images by name (`sampler_clouds`, also with
    the `fw_`, `fc_`, `pw_` and `pc_` prefixes) and through `sampler_rand00` to
    `sampler_rand15`. A random sampler can be limited to names with a prefix
    (`sampler_rand00_smalltiled`); the random choice is made once per `load_preset`.
  - `texsize_<name>` reports the image size. A texture the host does not add stays
    mid-grey.
- The `textures` cargo feature: `TextureImage::decode` reads JPEG, PNG and TGA files
  with the `image` crate and refuses images larger than `MAX_SIDE` on a side before it
  decodes them.
- `contact_sheet --textures DIR` (features `gpu,textures`) loads the textures each
  preset needs from a folder; give it once per folder.

## [0.2.0] - 2026-11-27

### Added

- MilkDrop 2 presets with warp and composite shaders, on the GPU: the `gpu` cargo
  feature and `Engine::with_gpu`, with the blur levels, noise textures and per-frame
  shader values. Shaders translate from HLSL to WGSL with wgslift at load time.
- `ComfortMode::Photosensitive`: slow brightness changes, dimmed peaks and slow blends.
- The `contact_sheet` example renders a grid of presets into a PNG, with the test music
  or a WAV file (`--music`), and optionally one row of frames over time per preset
  (`--times`). `--stats` measures how much each preset moves and how strongly it
  follows the bass.
- Preset shaders run with a budget of 1024 loop passes per pixel, so a loop that never
  ends cannot hang the GPU.
- On the GPU, a blend starts the new preset from the old image, as on the CPU.
- The docs on docs.rs include the `gpu` API.
- MilkDrop 3's shader functions `get_fft(pos)` and `get_fft_hz(freq)` on the GPU: a
  512-bin spectrum from 20 Hz (pos 0) to 20 kHz (pos 1) on a log scale, as levels from
  0 to 1 with a running auto-gain, so quiet and loud music both fill the range. The
  preset keys `FFTAttack` and `FFTDecay` set how fast the levels rise and fall (0 is
  instant, closer to 1 is slower; 0.5 and 0.7 when a preset leaves them out). A shader
  that does not call them costs nothing.
- Three CC0 shader presets in `presets::SHADER`: Tidewarp Sunrise, Tidewarp Lasers and
  Tidewarp Dancer. They follow the kick and the pitch of each lead note, and need
  `Engine::with_gpu`.

### Changed

- The simulation runs at 60 steps per second, as MilkDrop presets were tuned for.
- `ComfortMode::Off` is the default; `Standard`, `Calm` and the motion limiter are
  gone, and `FrameInfo::motion_scale` with them.
- Checked against MilkDrop 2 output: shapes are drawn under the waves, a shape's
  `rad = 1` reaches half the shorter side, textured shapes map the frame center to
  their center, `rot` turns `rot` radians per step, and `dy` moves by widths.
- Presets that split a name or a number over two code lines now load.
- GPU errors no longer panic. `render_into` returns `Error::Gpu` when the device is
  lost or a GPU operation fails, and `resize` keeps the size within the GPU's limit.
- `ParseError` is `#[non_exhaustive]`, and `PresetId` is opaque.
- `allow_shader_presets` also covers shaders that do not translate on a GPU engine:
  such presets play without their shaders. The `NeedsShaders` message points to
  `Engine::with_gpu`.
- A preset whose code runs out of fuel runs one step per `render_into` call, so it
  slows down instead of stalling the host.
- `unload_preset` frees the preset's slot for the next load, so a host that loads
  presets all the time no longer grows.
- Presets on the GPU keep no CPU feedback images.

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

[Unreleased]: https://github.com/LargeModGames/tidewarp/compare/v0.4.5...HEAD
[0.4.5]: https://github.com/LargeModGames/tidewarp/compare/v0.4.4...v0.4.5
[0.4.4]: https://github.com/LargeModGames/tidewarp/compare/v0.4.3...v0.4.4
[0.4.3]: https://github.com/LargeModGames/tidewarp/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/LargeModGames/tidewarp/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/LargeModGames/tidewarp/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/LargeModGames/tidewarp/compare/v0.3.1...v0.4.0
[0.3.1]: https://github.com/LargeModGames/tidewarp/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/LargeModGames/tidewarp/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/LargeModGames/tidewarp/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/LargeModGames/tidewarp/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/LargeModGames/tidewarp/releases/tag/v0.1.0
