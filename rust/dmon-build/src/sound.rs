//! Dmon Notify's chime: a warm two-note D5 -> A5 (perfect fifth).
use crate::tools::{self, Result};
use std::f64::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;

const RATE: u32 = 48_000;
const SECONDS: f64 = 0.42;

fn pluck(t: f64, pitch: f64, decay: f64, attack: f64) -> f64 {
    if t < 0.0 {
        return 0.0;
    }
    let mut level = (-t / decay).exp();
    if t < attack {
        level *= (FRAC_PI_2 * (t / attack)).sin().powi(2);
    }
    let tone = 0.78 * (TAU * pitch * t).sin()
        + 0.15 * (TAU * (pitch * 0.5) * t).sin()
        + 0.07 * (TAU * (pitch * 2.0) * t).sin() * (-t / 0.038).exp();
    level * tone
}

/// A stereo WAV file.
fn wav() -> Vec<u8> {
    let frames = (f64::from(RATE) * SECONDS) as u32;
    let samples: Vec<f64> = (0..frames).map(|i| {
        let t = f64::from(i) / f64::from(RATE);
        let sample = 0.56 * pluck(t, 587.33, 0.095, 0.010) + 0.68 * pluck(t - 0.068, 880.0, 0.130, 0.012);
        let left = (SECONDS - t) / 0.04;
        if left < 1.0 { sample * (FRAC_PI_2 * left.max(0.0)).sin().powi(2) } else { sample }
    }).collect();
    let peak = samples.iter().fold(0.0, |peak: f64, s| peak.max(s.abs()));
    let scale = 0.28 * 32767.0 / if peak > 0.0 { peak } else { 1.0 };

    let size = frames * 4;
    let mut out = Vec::with_capacity(size as usize + 44);
    out.extend(b"RIFF");
    out.extend((size + 36).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1u16, 2].map(u16::to_le_bytes).concat()); // PCM, stereo
    out.extend([RATE, RATE * 4].map(u32::to_le_bytes).concat());
    out.extend([4u16, 16].map(u16::to_le_bytes).concat());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    for sample in samples {
        let value = ((sample * scale).round_ties_even() as i16).to_le_bytes();
        out.extend([value, value].concat());
    }
    out
}

pub fn build(out: Option<PathBuf>) -> Result {
    let out = match out {
        Some(out) => out,
        None => tools::repo()?.join("assets/sounds/dmon-notify.wav"),
    };
    if let Some(dir) = out.parent() {
        tools::make_dir(dir)?;
    }
    tools::write(&out, wav())?;
    println!("wrote {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chime_is_quiet_and_starts_and_ends_silent() {
        let wav = wav();
        let samples: Vec<i16> = wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!((samples[0], samples[samples.len() - 1]), (0, 0));
        assert!(samples.iter().all(|s| s.unsigned_abs() <= (0.35 * 32767.0) as u16));
        assert!(wav == std::fs::read(tools::repo().unwrap().join("assets/sounds/dmon-notify.wav")).unwrap());
    }
}
