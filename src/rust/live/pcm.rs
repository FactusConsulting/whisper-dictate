//! Streaming 16 kHz mono float to 24 kHz little-endian PCM16.

use base64::{engine::general_purpose::STANDARD, Engine};

#[derive(Default)]
pub(super) struct Encoder {
    previous: Option<f32>,
    odd_length: bool,
    bytes: Vec<u8>,
}

impl Encoder {
    pub(super) fn encode(&mut self, pcm: &[f32], released: bool) -> Option<String> {
        self.bytes.clear();
        if !pcm.is_empty() {
            self.bytes.reserve(3 * pcm.len() + 4);
        }
        // Output times in input-sample units: 0, 2/3, 1 + 1/3, 2, ...
        // Preserve the phase and the left interpolation point across appends.
        for &sample in pcm {
            match self.previous.replace(sample) {
                None => self.write(sample),
                Some(left) if self.odd_length => self.write((left + 2.0 * sample) / 3.0),
                Some(left) => {
                    self.write((2.0 * left + sample) / 3.0);
                    self.write(sample);
                }
            }
            self.odd_length = !self.odd_length;
        }
        // Hold the final sample through the last fractional interval.
        if released && !self.odd_length {
            if let Some(last) = self.previous.take() {
                self.write(last);
            }
        }
        (!self.bytes.is_empty()).then(|| STANDARD.encode(&self.bytes))
    }

    fn write(&mut self, sample: f32) {
        let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_capture_ticks_neither_repeat_samples_nor_discard_the_release_tail() {
        let mut encoder = Encoder::default();
        assert_eq!(encoder.encode(&[], false), None);
        let chunk = encoder.encode(&[0.0, 1.0], false).unwrap();
        assert_eq!(STANDARD.decode(chunk).unwrap(), [0, 0, 0x55, 0x55]);
        assert_eq!(encoder.encode(&[], false), None);
        let tail = encoder.encode(&[], true).unwrap();
        assert_eq!(STANDARD.decode(tail).unwrap(), [0xff, 0x7f]);
        assert_eq!(encoder.encode(&[], true), None);
    }
}
