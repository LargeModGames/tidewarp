//! Plays the built-in presets in a truecolor terminal, two pixels per character cell.
//!
//! ```text
//! cargo run --release --example terminal
//! cargo run --release --example terminal -- --calm --size 120x40
//! ffmpeg -re -i song.mp3 -f f32le -ac 2 -ar 44100 - | cargo run --release --example terminal -- --stdin
//! ```
//!
//! Without `--stdin` it plays a synthetic beat. Press Ctrl+C to stop. `--size` sets the
//! image in character cells; the status line takes one more row.

use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tidewarp::{ComfortMode, Config, Engine, Transition, presets};

const RATE: u32 = 44_100;
const SECONDS_PER_PRESET: f64 = 20.0;

struct Options {
    cols: u32,
    rows: u32,
    comfort: ComfortMode,
    stdin: bool,
}

fn options() -> Options {
    let mut options = Options {
        cols: 80,
        rows: 23,
        comfort: ComfortMode::Standard,
        stdin: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--calm" => options.comfort = ComfortMode::Calm,
            "--off" => options.comfort = ComfortMode::Off,
            "--stdin" => options.stdin = true,
            "--size" => {
                let size = args.next().unwrap_or_default();
                if let Some((c, r)) = size.split_once('x') {
                    options.cols = c.parse().unwrap_or(options.cols).clamp(8, 1000);
                    options.rows = r.parse().unwrap_or(options.rows).clamp(4, 500);
                }
            }
            other => eprintln!("ignoring unknown argument {other}"),
        }
    }
    options
}

/// A simple beat: a kick drum at 120 BPM, a bass line and a soft high tone.
fn synth(start: usize, frames: usize) -> Vec<f32> {
    (start..start + frames)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            let beat = (t * 2.0).fract();
            let kick = (-beat * 18.0).exp() * (t * 55.0 * std::f32::consts::TAU).sin();
            let note = [55.0, 55.0, 65.4, 49.0][(t / 2.0) as usize % 4];
            let bass = 0.25 * (t * note * std::f32::consts::TAU).sin();
            let high = 0.06 * (t * 1760.0 * std::f32::consts::TAU).sin() * (t * 0.5).sin().abs();
            let left = 0.6 * kick + bass + high;
            let right = 0.6 * kick + bass - high;
            [left, right]
        })
        .collect()
}

/// Reads interleaved stereo f32 samples from stdin on a background thread.
fn stdin_audio() -> mpsc::Receiver<Vec<f32>> {
    const FRAME_BYTES: usize = 8;
    // A small bounded queue: when the player falls behind, the reader waits.
    let (tx, rx) = mpsc::sync_channel(16);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut bytes = vec![0u8; 4096 * FRAME_BYTES];
        let mut filled = 0;
        while let Ok(n) = stdin.read(&mut bytes[filled..]) {
            if n == 0 {
                break;
            }
            filled += n;
            // Send whole stereo frames; a partial frame waits for the next read.
            let whole = filled - filled % FRAME_BYTES;
            let samples = bytes[..whole]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect();
            bytes.copy_within(whole..filled, 0);
            filled -= whole;
            if tx.send(samples).is_err() {
                break;
            }
        }
    });
    rx
}

fn main() {
    let options = options();
    let (width, height) = (options.cols, options.rows * 2);
    let mut engine = Engine::new(Config {
        width,
        height,
        comfort: options.comfort,
        ..Config::default()
    });
    let ids: Vec<_> = presets::ALL
        .iter()
        .map(|p| engine.load_preset(p.text).expect("built-in presets load"))
        .collect();
    let mut current = 0;
    engine
        .switch_to(ids[current], Transition::Cut)
        .expect("preset exists");

    let audio = options.stdin.then(stdin_audio);
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let mut frame_text = String::new();
    let started = Instant::now();
    let mut switched_at = 0.0;
    let mut synth_clock = 0usize;
    print!("\x1b[2J");

    loop {
        let now = started.elapsed().as_secs_f64();
        match &audio {
            Some(rx) => {
                while let Ok(samples) = rx.try_recv() {
                    engine.push_pcm(&samples, 2, RATE);
                }
            }
            None => {
                let due = (now * f64::from(RATE)) as usize;
                if due > synth_clock {
                    engine.push_pcm(&synth(synth_clock, due - synth_clock), 2, RATE);
                    synth_clock = due;
                }
            }
        }
        if now - switched_at > SECONDS_PER_PRESET {
            current = (current + 1) % ids.len();
            engine
                .switch_to(ids[current], Transition::Blend(3.0))
                .expect("preset exists");
            switched_at = now;
        }

        let info = engine
            .render_into(now, &mut rgba, (width * 4) as usize)
            .expect("buffer fits");
        frame_text.clear();
        frame_text.push_str("\x1b[H");
        let w = width as usize;
        for row in 0..options.rows as usize {
            for col in 0..w {
                let top = &rgba[((row * 2) * w + col) * 4..];
                let bottom = &rgba[((row * 2 + 1) * w + col) * 4..];
                frame_text.push_str(&format!(
                    "\x1b[38;2;{};{};{}m\x1b[48;2;{};{};{}m\u{2580}",
                    top[0], top[1], top[2], bottom[0], bottom[1], bottom[2]
                ));
            }
            frame_text.push_str("\x1b[0m\r\n");
        }
        frame_text.push_str(&format!(
            "\x1b[0m {} | {:?} | motion {:.2}{}   \x1b[K",
            presets::ALL[current].name,
            options.comfort,
            info.motion_scale,
            if info.flash_limited {
                " | flash limited"
            } else {
                ""
            },
        ));
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(frame_text.as_bytes());
        let _ = out.flush();

        let next = started + Duration::from_secs_f64((now * 30.0).floor() / 30.0 + 1.0 / 30.0);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}
