//! The sounds of the pads

use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, bail};
use symphonia::core::{audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions, io::MediaSourceStream, meta::MetadataOptions, probe::Hint};

/// Longer files would only fill up the memory, 10 minutes are 200 MB
const LONGEST: usize = 10 * 60;

pub struct Sound {
    pub rate: u32,
    pub frames: Vec<[f32; 2]>,
}

impl Sound {
    #[inline]
    pub fn at(&self, position: f64) -> [f32; 2] {
        let i = position as usize;
        let t = (position - i as f64) as f32;
        let get = |i: usize| self.frames.get(i).copied().unwrap_or_default();
        let (a, b, c, d) = (get(i.saturating_sub(1)), get(i), get(i + 1), get(i + 2));
        [0, 1].map(|s| b[s] + 0.5 * t * (c[s] - a[s] + t * (2.0 * a[s] - 5.0 * b[s] + 4.0 * c[s] - d[s] + t * (3.0 * (b[s] - c[s]) + d[s] - a[s]))))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let spec = hound::WavSpec { channels: 2, sample_rate: self.rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut file = hound::WavWriter::create(path, spec)?;
        for value in self.frames.iter().flatten() {
            file.write_sample(*value)?;
        }
        Ok(file.finalize()?)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(extension);
        }
        let source = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
        let probed = symphonia::default::get_probe().format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
            .context("This isn't a sound this program is able to play")?;
        let mut format = probed.format;
        let track = format.default_track().context("There's no sound in this file")?;
        let (id, mut decoder) = (track.id, symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?);
        let (mut frames, mut rate) = (vec![], 0);
        while let Ok(packet) = format.next_packet() {
            if packet.track_id() != id { continue }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                // A damaged part is skipped
                Err(Error::DecodeError(_)) => continue,
                Err(_) => break,
            };
            let spec = *decoded.spec();
            rate = spec.rate;
            let channels = spec.channels.count();
            let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            buffer.copy_interleaved_ref(decoded);
            frames.extend(buffer.samples().chunks_exact(channels).map(|f| [f[0], f[1.min(channels - 1)]]));
            if frames.len() > LONGEST * rate as usize { bail!("It's longer than 10 minutes") }
        }
        if frames.is_empty() { bail!("There's no sound in this file") }
        Ok(Self { rate, frames })
    }
}
