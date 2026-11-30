//! Writing a WAV file as the blocks arrive.
//!
//! The header goes down first with a zero length and is patched when the file closes, so a long
//! recording never has to know its own length in advance. Sixteen, twenty-four and thirty-two bit
//! integers: the three depths a DJ's material is mastered at, and the three the settings offer.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

/// Bytes one sample takes at `bits`.
#[must_use]
pub fn bytes_per_sample(bits: u8) -> usize {
    match bits {
        16 => 2,
        24 => 3,
        _ => 4,
    }
}

/// The depth a file is written at, clamped to the three the writer knows.
#[must_use]
pub fn accepted_bits(bits: u8) -> u8 {
    match bits {
        16 | 24 | 32 => bits,
        _ => 24,
    }
}

/// A WAV file being written.
#[derive(Debug)]
pub struct Wav {
    file: BufWriter<File>,
    bits: u8,
    channels: u16,
    rate: u32,
    /// Bytes written into the data chunk so far.
    data_bytes: u64,
    /// Frames written so far.
    frames: u64,
}

impl Wav {
    /// Create the file and write the header of an empty recording.
    pub fn create(path: &Path, sample_rate: u32, bits: u8) -> io::Result<Self> {
        let bits = accepted_bits(bits);
        let file = File::create(path)?;
        let mut writer = Self {
            file: BufWriter::with_capacity(1 << 18, file),
            bits,
            channels: 2,
            rate: sample_rate.max(1),
            data_bytes: 0,
            frames: 0,
        };
        writer.write_header()?;
        writer.file.flush()?;
        Ok(writer)
    }

    /// Bits per sample of the file.
    #[must_use]
    pub fn bits(&self) -> u8 {
        self.bits
    }

    /// Frames written so far.
    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The header, carrying whatever length the file has reached.
    fn write_header(&mut self) -> io::Result<()> {
        let block_align = self.channels * bytes_per_sample(self.bits) as u16;
        let byte_rate = u32::from(block_align) * self.rate;
        let riff = 36 + self.data_bytes.min(u64::from(u32::MAX - 36));
        self.file.write_all(b"RIFF")?;
        self.file.write_all(&(riff as u32).to_le_bytes())?;
        self.file.write_all(b"WAVEfmt ")?;
        self.file.write_all(&16u32.to_le_bytes())?;
        self.file.write_all(&1u16.to_le_bytes())?;
        self.file.write_all(&self.channels.to_le_bytes())?;
        self.file.write_all(&self.rate.to_le_bytes())?;
        self.file.write_all(&byte_rate.to_le_bytes())?;
        self.file.write_all(&block_align.to_le_bytes())?;
        self.file.write_all(&u16::from(self.bits).to_le_bytes())?;
        self.file.write_all(b"data")?;
        self.file
            .write_all(&(self.data_bytes.min(u64::from(u32::MAX)) as u32).to_le_bytes())?;
        Ok(())
    }

    /// Append `frames` stereo frames.
    pub fn write(&mut self, block: &[f32], frames: usize) -> io::Result<()> {
        let frames = frames.min(block.len() / 2);
        if frames == 0 {
            return Ok(());
        }
        let mut out = Vec::with_capacity(frames * 2 * bytes_per_sample(self.bits));
        match self.bits {
            16 => {
                for sample in &block[..frames * 2] {
                    let value = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                    out.extend_from_slice(&value.to_le_bytes());
                }
            }
            24 => {
                for sample in &block[..frames * 2] {
                    let value = (sample.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    out.extend_from_slice(&value.to_le_bytes()[..3]);
                }
            }
            _ => {
                for sample in &block[..frames * 2] {
                    let value =
                        (f64::from(sample.clamp(-1.0, 1.0)) * 2_147_483_647.0).round() as i32;
                    out.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        self.file.write_all(&out)?;
        self.data_bytes += out.len() as u64;
        self.frames += frames as u64;
        Ok(())
    }

    /// Patch the lengths and hand the file back to the disk.
    pub fn finish(mut self) -> io::Result<()> {
        // An odd data chunk needs a pad byte before anything may follow it.
        if self.data_bytes % 2 == 1 {
            self.file.write_all(&[0u8])?;
        }
        self.file.flush()?;
        let mut file = self.file.into_inner().map_err(|error| error.into_error())?;
        file.seek(SeekFrom::Start(0))?;
        let mut patched = BufWriter::with_capacity(1 << 16, &mut file);
        let block_align = self.channels * bytes_per_sample(self.bits) as u16;
        let byte_rate = u32::from(block_align) * self.rate;
        let riff = 36 + self.data_bytes.min(u64::from(u32::MAX - 36));
        patched.write_all(b"RIFF")?;
        patched.write_all(&(riff as u32).to_le_bytes())?;
        patched.write_all(b"WAVEfmt ")?;
        patched.write_all(&16u32.to_le_bytes())?;
        patched.write_all(&1u16.to_le_bytes())?;
        patched.write_all(&self.channels.to_le_bytes())?;
        patched.write_all(&self.rate.to_le_bytes())?;
        patched.write_all(&byte_rate.to_le_bytes())?;
        patched.write_all(&block_align.to_le_bytes())?;
        patched.write_all(&u16::from(self.bits).to_le_bytes())?;
        patched.write_all(b"data")?;
        patched.write_all(&(self.data_bytes.min(u64::from(u32::MAX)) as u32).to_le_bytes())?;
        patched.flush()?;
        drop(patched);
        file.sync_all()?;
        Ok(())
    }
}
