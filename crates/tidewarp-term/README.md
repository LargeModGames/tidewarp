# tidewarp-term

Fast Kitty and Sixel encoders for animated RGBA frames in a terminal, made for
[tidewarp](https://github.com/LargeModGames/tidewarp) visualizers but usable with any
frame source. No dependencies.

- **Kitty:** RGB frames, base64 in chunks, scaled by the terminal to a cell area. Each
  frame replaces the one before under the same image id.
- **Sixel:** a palette of up to 256 colors made from each frame by median cut, so dark
  frames keep their dark shades without dithering. Each Sixel pixel is drawn `scale`
  terminal pixels tall through the pixel aspect ratio, so the terminal decodes one row
  per image row. A maximized Windows Terminal runs at approximately 55 frames per second.
- **`fit`:** the render size for a cell area within a pixel budget.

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
