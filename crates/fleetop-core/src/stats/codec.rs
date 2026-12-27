use anyhow::{Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::cell::RefCell;
use zstd::bulk::{Compressor, Decompressor};

// Trained on synthetic Postcard states and metrics (1–16 devices). These bytes
// and the order of serialized fields are part of the v1 on-disk format.
const DICTIONARY: &[u8; 2048] = include_bytes!("statistics-postcard-v1.zdict");
// A raw state or metrics record ends in a bool or a terminating varint
// (high bit clear), so only compressed records need a tag.
const ZSTD: u8 = 0xff;
// Bound allocations from a damaged frame header. Larger values stay lossless.
const MAX_FRAME: usize = 16 * 1024 * 1024;

pub(super) struct Codec {
    encoder: RefCell<Compressor<'static>>,
    decoder: RefCell<Decompressor<'static>>,
}

impl Codec {
    pub fn new() -> Result<Self> {
        Ok(Self {
            encoder: RefCell::new(Compressor::with_dictionary(13, DICTIONARY)?),
            decoder: RefCell::new(Decompressor::with_dictionary(DICTIONARY)?),
        })
    }

    pub fn encode(&self, value: &impl Serialize) -> Result<Vec<u8>> {
        let raw = postcard::to_allocvec(value)?;
        ensure!(
            raw.last() != Some(&ZSTD),
            "Invalid statistics record ending"
        );
        if raw.len() <= MAX_FRAME {
            let mut packed = self.encoder.borrow_mut().compress(&raw)?;
            if packed.len() + 1 < raw.len() {
                packed.push(ZSTD);
                return Ok(packed);
            }
        }
        Ok(raw)
    }

    pub fn decode<T: DeserializeOwned>(&self, bytes: &[u8]) -> Result<T> {
        let unpacked;
        let raw = if let Some(data) = bytes.strip_suffix(&[ZSTD]) {
            let size = zstd::zstd_safe::get_frame_content_size(data)
                .ok()
                .flatten()
                .filter(|&n| n <= MAX_FRAME as u64)
                .ok_or_else(|| anyhow::anyhow!("Invalid statistics frame size"))?;
            unpacked = self.decoder.borrow_mut().decompress(data, size as usize)?;
            &unpacked
        } else {
            bytes
        };
        let (value, rest) = postcard::take_from_bytes(raw)?;
        ensure!(rest.is_empty(), "Unexpected trailing statistics data");
        Ok(value)
    }
}
