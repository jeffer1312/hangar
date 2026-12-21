//! Reamostragem por interpolação linear, para levar o áudio de e para os 48 kHz do Opus.

pub struct Resampler { step: f64, position: f64, last: Option<f32> }

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self { Self { step: from as f64 / to as f64, position: 0.0, last: None } }
    /// Interpolação linear; `position` e `last` atravessam as chamadas para não estalar na emenda dos blocos.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() { return; }
        if (self.step - 1.0).abs() < f64::EPSILON { out.extend_from_slice(input); return; }
        // Primeiro bloco: sem amostra anterior, repete a primeira em vez de interpolar a partir do silêncio.
        let last = self.last.unwrap_or(input[0]);
        let at = |i: isize| if i < 0 { last } else { input[i as usize] };
        while self.position < input.len() as f64 {
            let index = self.position.floor() as isize - 1;
            let fraction = (self.position - self.position.floor()) as f32;
            let (a, b) = (at(index), at(index + 1));
            out.push(a + (b - a) * fraction);
            self.position += self.step;
        }
        self.position -= input.len() as f64;
        self.last = input.last().copied();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_keeps_duration_across_calls() {
        let mut r = Resampler::new(48_000, 44_100);
        let mut out = Vec::new();
        for _ in 0..50 { r.push(&[0.5; 960], &mut out); } // 1 s em blocos de 20 ms
        assert!((out.len() as i64 - 44_100).abs() <= 2, "{}", out.len());
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-6));
    }

    #[test]
    fn resampler_same_rate_is_identity() {
        let mut r = Resampler::new(48_000, 48_000);
        let mut out = Vec::new();
        let input: Vec<f32> = (0..960).map(|i| i as f32 / 960.).collect();
        r.push(&input, &mut out);
        assert_eq!(out, input);
    }
}
