//! Small JPEG previews for the library grid, cached at
//! `.foto/thumbs/<hash[..2]>/<hash>.jpg` and made on first request.

use anyhow::{bail, Result};
use image::{codecs::jpeg::JpegEncoder, DynamicImage, ImageDecoder, ImageReader};
use std::fs;
use std::path::PathBuf;

use crate::{Library, MediaItem, MediaKind};

/// Longest side of a thumbnail, in pixels.
pub const THUMB_SIZE: u32 = 512;

impl Library {
    /// Path of the item's thumbnail, made now if needed. Errors for formats the
    /// image decoder cannot read (HEIC, RAW, video): the UI draws those itself.
    pub fn thumbnail(&self, item: &MediaItem) -> Result<PathBuf> {
        let out = self
            .foto_dir()
            .join("thumbs")
            .join(&item.hash[..2])
            .join(format!("{}.jpg", item.hash));
        if out.exists() {
            return Ok(out);
        }
        if item.kind != MediaKind::Photo {
            bail!("no thumbnail for videos");
        }
        let src = self.abs_path(item);
        let mut decoder = ImageReader::open(&src)?
            .with_guessed_format()?
            .into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut img = DynamicImage::from_decoder(decoder)?;
        img.apply_orientation(orientation);
        let thumb = img.thumbnail(THUMB_SIZE, THUMB_SIZE).to_rgb8();
        fs::create_dir_all(out.parent().unwrap())?;
        let tmp = out.with_extension("jpg.tmp");
        {
            let mut f = std::io::BufWriter::new(fs::File::create(&tmp)?);
            JpegEncoder::new_with_quality(&mut f, 82).encode_image(&thumb)?;
        }
        fs::rename(&tmp, &out)?;
        Ok(out)
    }
}
