//! Toque curto de aviso (convite novo da empresa, pedido de acesso), tocado numa thread própria.
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub(super) fn play() {
    std::thread::spawn(|| if let Err(error) = play_blocking() { eprintln!("chime: {error}") });
}

// ponytail: só saída em f32 (o padrão do PipeWire, do CoreAudio e do WASAPI); outro formato fica sem som.
fn play_blocking() -> Result<(), String> {
    let device = cpal::default_host().default_output_device().ok_or("sem saída de áudio")?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    if config.sample_format() != cpal::SampleFormat::F32 { return Err(format!("formato {:?}", config.sample_format())) }
    let channels = usize::from(config.channels().max(1));
    let samples = tone(config.sample_rate() as f32);
    let length = samples.len() as f32 / config.sample_rate() as f32;
    let mut at = 0;
    let stream = device.build_output_stream::<f32, _, _>(config.config(), move |out: &mut [f32], _| {
        for frame in out.chunks_mut(channels) {
            frame.fill(samples.get(at).copied().unwrap_or(0.));
            at += 1;
        }
    }, |e| eprintln!("chime: {e}"), None).map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_secs_f32(length + 0.15));
    Ok(())
}

/// Duas notas curtas (880 Hz e 1320 Hz), com ataque de 10 ms e queda até o fim de cada uma.
fn tone(rate: f32) -> Vec<f32> {
    let note = (rate * 0.12) as usize;
    (0..note * 2).map(|i| {
        let (freq, j) = if i < note { (880., i) } else { (1320., i - note) };
        let envelope = (j as f32 / (rate * 0.01)).min(1.) * (1. - j as f32 / note as f32);
        0.18 * envelope * (std::f32::consts::TAU * freq * j as f32 / rate).sin()
    }).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_chime_is_two_short_notes_that_start_and_end_silent() {
        let samples = super::tone(48_000.);
        assert_eq!(samples.len(), 2 * 5_760);
        assert!(samples.iter().all(|s| s.abs() <= 0.18));
        assert_eq!(samples[0], 0.);
        assert!(samples[5_759].abs() < 0.01 && samples.last().unwrap().abs() < 0.01);
    }
}
