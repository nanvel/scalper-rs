use rodio::{OutputStream, Sink, buffer::SamplesBuffer};
use std::f32::consts::TAU;

const SAMPLE_RATE: u32 = 44_100;
/// Overall loudness of the rendered sound (peak amplitude, 0..1).
const VOLUME: f32 = 0.3;

#[derive(Debug, Clone)]
pub enum Sound {
    Alert,
    OrderFilled,
}

/// One struck note: a soft bell / marimba-like tone that rings out.
struct Note {
    freq: f32,
    start_ms: u32,
    /// Time for the note to fade by ~60 dB.
    ring_ms: u32,
    gain: f32,
}

impl Sound {
    pub fn play(&self) -> anyhow::Result<()> {
        let (_stream, stream_handle) = OutputStream::try_default()?;
        let sink = Sink::try_new(&stream_handle)?;
        sink.append(SamplesBuffer::new(1, SAMPLE_RATE, self.render()));
        sink.sleep_until_end();
        Ok(())
    }

    fn notes(&self) -> Vec<Note> {
        match self {
            // A quick, bright rising arpeggio (C6 E6 G6): "done".
            Sound::OrderFilled => vec![
                Note {
                    freq: 1046.50,
                    start_ms: 0,
                    ring_ms: 450,
                    gain: 0.8,
                },
                Note {
                    freq: 1318.51,
                    start_ms: 70,
                    ring_ms: 450,
                    gain: 0.8,
                },
                Note {
                    freq: 1567.98,
                    start_ms: 140,
                    ring_ms: 700,
                    gain: 1.0,
                },
            ],
            // A gentle "ding-dong" (E6 then C6) that rings longer: "look here".
            Sound::Alert => vec![
                Note {
                    freq: 1318.51,
                    start_ms: 0,
                    ring_ms: 900,
                    gain: 1.0,
                },
                Note {
                    freq: 1046.50,
                    start_ms: 260,
                    ring_ms: 1200,
                    gain: 0.9,
                },
            ],
        }
    }

    /// Mono f32 samples at SAMPLE_RATE, peak-normalized to VOLUME.
    fn render(&self) -> Vec<f32> {
        let notes = self.notes();
        let total_ms = notes
            .iter()
            .map(|n| n.start_ms + n.ring_ms)
            .max()
            .unwrap_or(0);
        let len = ms_to_samples(total_ms);
        let mut out = vec![0.0f32; len];

        for note in &notes {
            let start = ms_to_samples(note.start_ms);
            let ring = ms_to_samples(note.ring_ms);
            for i in 0..ring.min(len - start) {
                out[start + i] += note.gain * voice(note.freq, i, ring);
            }
        }

        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        if peak > 0.0 {
            let k = VOLUME / peak;
            out.iter_mut().for_each(|s| *s *= k);
        }
        out
    }
}

fn ms_to_samples(ms: u32) -> usize {
    (ms as u64 * SAMPLE_RATE as u64 / 1000) as usize
}

/// Sample `i` of a note lasting `len` samples: a fundamental plus a few soft,
/// faster-decaying partials, with a short attack and an exponential ring-out
/// that reaches exactly zero at the end (no clicks).
fn voice(freq: f32, i: usize, len: usize) -> f32 {
    // (frequency ratio, amplitude, decay speed relative to the fundamental)
    const PARTIALS: [(f32, f32, f32); 4] = [
        (1.0, 1.0, 1.0),
        (2.0, 0.22, 2.2),
        (3.0, 0.07, 3.5),
        (4.0, 0.04, 5.0),
    ];
    const ATTACK_S: f32 = 0.004;

    let t = i as f32 / SAMPLE_RATE as f32;
    let dur = len as f32 / SAMPLE_RATE as f32;
    // -60 dB over the note's length.
    let base_decay = 6.9 / dur;

    let attack = (t / ATTACK_S).min(1.0);
    let attack = attack * attack * (3.0 - 2.0 * attack);
    // Last 10% fades linearly to zero so the tail never ends abruptly.
    let tail = ((1.0 - t / dur) / 0.1).clamp(0.0, 1.0);

    let tone: f32 = PARTIALS
        .iter()
        .map(|&(ratio, amp, decay)| {
            amp * (-base_decay * decay * t).exp() * (TAU * freq * ratio * t).sin()
        })
        .sum();

    tone * attack * tail
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_sounds_are_clean() {
        for sound in [Sound::OrderFilled, Sound::Alert] {
            let samples = sound.render();
            assert!(!samples.is_empty());
            let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!((peak - VOLUME).abs() < 1e-4, "{sound:?} peak {peak}");
            // Starts and ends silently, so there is no click.
            assert!(samples[0].abs() < 1e-3);
            assert!(samples.last().unwrap().abs() < 1e-3);
        }
    }

    /// Listen to the sounds: `cargo test play_sounds -- --ignored`.
    #[test]
    #[ignore]
    fn play_sounds() {
        for sound in [Sound::OrderFilled, Sound::Alert] {
            sound.play().unwrap();
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}
