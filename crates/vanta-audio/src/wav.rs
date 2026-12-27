//! WAV files, as far as the tests' sounds and the page's recordings need
//! them: 16, 24 and 32-bit samples and floats, any number of channels.

/// A sound: interleaved samples, 1.0 the loudest.
#[derive(Debug, Clone, PartialEq)]
pub struct Wav {
    pub rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

const PCM: u16 = 1;
const FLOAT: u16 = 3;
/// The real kind is told in the longer header's own field.
const LONGER: u16 = 0xFFFE;

impl Wav {
    /// None when it is no WAV file of a kind this reads.
    pub fn read(bytes: &[u8]) -> Option<Wav> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
        let u32_at = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
        if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
            return None;
        }
        let mut at = 12;
        let mut kind = None;
        loop {
            let (name, len) = (bytes.get(at..at + 4)?, u32_at(at + 4)? as usize);
            let body = at + 8;
            if name == b"fmt " {
                let mut tag = u16_at(body)?;
                if tag == LONGER {
                    tag = u16_at(body + 24)?;
                }
                kind = Some((
                    tag,
                    u16_at(body + 2)?,
                    u32_at(body + 4)?,
                    u16_at(body + 14)?,
                ));
            } else if name == b"data" {
                let (tag, channels, rate, bits) = kind?;
                // A recording cut off has less than it says.
                let end = body.saturating_add(len).min(bytes.len());
                let data = &bytes[body..end];
                let samples: Vec<f32> = match (tag, bits) {
                    (PCM, 16) => each(data, |b| f32::from(i16::from_le_bytes(b)) / 32_768.0),
                    (PCM, 24) => each(data, |[a, b, c]| {
                        i32::from_le_bytes([0, a, b, c]) as f32 / 2_147_483_648.0
                    }),
                    (PCM, 32) => each(data, |b| i32::from_le_bytes(b) as f32 / 2_147_483_648.0),
                    (FLOAT, 32) => each(data, f32::from_le_bytes),
                    _ => return None,
                };
                return (channels > 0 && rate > 0).then_some(Wav {
                    rate,
                    channels,
                    samples,
                });
            }
            // Every part begins at an even place.
            at = body.checked_add(len)?.checked_add(len % 2)?;
        }
    }

    /// As a file of 32-bit floats.
    pub fn write(&self) -> Vec<u8> {
        let data = self.samples.len() * 4;
        let frame = self.channels * 4;
        let mut out = Vec::with_capacity(44 + data);
        out.extend(b"RIFF");
        out.extend((36 + data as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(FLOAT.to_le_bytes());
        out.extend(self.channels.to_le_bytes());
        out.extend(self.rate.to_le_bytes());
        out.extend((self.rate * u32::from(frame)).to_le_bytes());
        out.extend(frame.to_le_bytes());
        out.extend(32u16.to_le_bytes());
        out.extend(b"data");
        out.extend((data as u32).to_le_bytes());
        out.extend(self.samples.iter().flat_map(|s| s.to_le_bytes()));
        out
    }
}

fn each<const N: usize>(data: &[u8], sample: impl Fn([u8; N]) -> f32) -> Vec<f32> {
    data.as_chunks().0.iter().map(|b| sample(*b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_comes_back_as_it_was_written() {
        let w = Wav {
            rate: 48_000,
            channels: 2,
            samples: vec![0.0, 0.5, -1.0, 0.25],
        };
        assert_eq!(Wav::read(&w.write()), Some(w.clone()));
        // Cut off in the middle, what is there is read.
        let cut = &w.write()[..44 + 8];
        assert_eq!(Wav::read(cut).unwrap().samples, w.samples[..2]);
        for n in 0..44 {
            assert_eq!(
                Wav::read(&w.write()[..n]).map(|w| w.samples.len()),
                None,
                "{n}"
            );
        }
    }

    #[test]
    fn whole_numbers_and_the_longer_header_are_read() {
        let file = |tag: u16, bits: u16, longer: bool, data: &[u8]| {
            let mut fmt = vec![];
            fmt.extend(if longer { LONGER } else { tag }.to_le_bytes());
            fmt.extend(1u16.to_le_bytes());
            fmt.extend(44_100u32.to_le_bytes());
            fmt.extend([0; 6]);
            fmt.extend(bits.to_le_bytes());
            if longer {
                fmt.extend([0; 8]);
                fmt.extend(tag.to_le_bytes());
                fmt.extend([0; 14]);
            }
            let mut out = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt ".to_vec();
            out.extend((fmt.len() as u32).to_le_bytes());
            out.extend(fmt);
            out.extend(b"data");
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(data);
            Wav::read(&out).map(|w| w.samples)
        };
        assert_eq!(
            file(PCM, 16, false, &[0, 0x40, 0, 0x80]),
            Some(vec![0.5, -1.0])
        );
        assert_eq!(file(PCM, 24, true, &[0, 0, 0xC0]), Some(vec![-0.5]));
        assert_eq!(file(PCM, 32, false, &[0, 0, 0, 0x20]), Some(vec![0.25]));
        assert_eq!(
            file(FLOAT, 32, true, &0.75f32.to_le_bytes()),
            Some(vec![0.75])
        );
        assert_eq!(file(PCM, 8, false, &[1, 2]), None);
    }
}
