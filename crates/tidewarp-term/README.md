# tidewarp-term

Fast Kitty and Sixel encoders for animated RGBA frames in a terminal, made for
[tidewarp](https://github.com/LargeModGames/tidewarp) visualizers but usable with any
frame source. No dependencies.

- **Kitty:** RGB frames scaled by the terminal to a cell area. Each frame replaces the
  one before under the same image id. `kitty::FileFrames` sends each frame as a
  temporary file in `/dev/shm` that the terminal reads and deletes, so 60 frames per
  second stay possible at the larger Kitty pixel budget; ask `FileFrames::query` first,
  and send base64 in chunks with `kitty::encode` when the terminal does not answer `OK`
  (for example over ssh).
- **Sixel:** a palette of up to 256 colors for each frame. A frame with that few colors
  gets them exactly. Other frames get a palette that k-means refines from the last
  frame, so still areas keep their colors, and an ordered dither between the two
  nearest registers, so gradients do not band. Keep one `Encoder` for one stream of
  frames. Each Sixel pixel is drawn `scale`
  terminal pixels tall through the pixel aspect ratio, so the terminal decodes one row
  per image row. A maximized Windows Terminal runs at approximately 55 frames per second.
- **`fit`:** the render size for a cell area within a pixel budget: 100,000 pixels for
  Sixel, 400,000 for Kitty, which scales smoothly in full color.

```rust
use tidewarp_term::{Protocol, fit, sixel};

let size = fit(Protocol::Sixel, (80, 24), (10, 20));
let rgba = vec![0u8; (size.width * size.height * 4) as usize];
let mut out = Vec::new();
sixel::Encoder::default().encode(&rgba, (size.width, size.height), size.scale, 256, &mut out);
// Move the cursor to the top-left cell of the area, then write `out` to the terminal.
```

Detecting the protocol, the cell size and the Sixel register count is up to the host;
[mavi](https://github.com/LargeModGames/mavi) shows one way with terminal queries.

Wrap each frame in synchronized output (`CSI ? 2026 h` ... `CSI ? 2026 l`), so a
terminal shows complete frames only.

## License

MIT or Apache-2.0, at your option.
