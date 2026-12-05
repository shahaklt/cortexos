//! Screenshot region blur. A rule is a rectangle, in fractions of the window image, kept for a
//! window title. Every screenshot whose title matches has those regions pixelated before OCR and
//! before anything is stored, so blurred content is never read, screened, indexed or kept.
//!
//! Matching is case-insensitive substring on the window title, so a rule saved for
//! "Banking - Firefox" also covers that page's other tabs with the same title prefix.

use crate::Record;
use crate::source::SourceResult;
use rusqlite::params;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct BlurRegion {
    pub id: i64,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Record {
    pub fn add_blur_region(&self, title: &str, x: f64, y: f64, width: f64, height: f64) -> SourceResult<i64> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > 300 {
            return Err("Expected a window title of 1 to 300 characters".into());
        }
        let valid = |value: f64| value.is_finite() && (0.0..=1.0).contains(&value);
        if ![x, y, width, height].into_iter().all(valid) || width <= 0.0 || height <= 0.0 || x + width > 1.0001 || y + height > 1.0001 {
            return Err("Regions are fractions of the window: x, y, width and height between 0 and 1".into());
        }
        let writer = self.writer.lock().unwrap();
        Ok(writer.query_row(
            "INSERT INTO blur_regions(title, x, y, width, height) VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
            params![title, x, y, width, height],
            |row| row.get(0),
        )?)
    }

    pub fn remove_blur_region(&self, id: i64) -> SourceResult<bool> {
        let writer = self.writer.lock().unwrap();
        Ok(writer.execute("DELETE FROM blur_regions WHERE id = ?1", [id])? > 0)
    }

    pub fn blur_regions(&self) -> SourceResult<Vec<BlurRegion>> {
        Ok(self.read(|db| {
            let mut query = db.prepare("SELECT id, title, x, y, width, height FROM blur_regions ORDER BY title, id")?;
            query
                .query_map([], |row| {
                    Ok(BlurRegion {
                        id: row.get(0)?,
                        title: row.get(1)?,
                        x: row.get(2)?,
                        y: row.get(3)?,
                        width: row.get(4)?,
                        height: row.get(5)?,
                    })
                })?
                .collect()
        })?)
    }

    /// The latest screenshot for each recent window title, for drawing blur regions over it.
    pub fn blur_candidates(&self) -> SourceResult<Vec<serde_json::Value>> {
        Ok(self.read(|db| {
            let mut query = db.prepare(
                "SELECT s.id, s.occurred_at, s.window_title,
                        coalesce((SELECT m.dominant_app FROM moments m WHERE m.start = s.occurred_at - ((s.occurred_at % 300) + 300) % 300), '')
                 FROM screenshots s
                 WHERE s.window_title <> ''
                   AND s.id = (SELECT max(s2.id) FROM screenshots s2 WHERE s2.window_title = s.window_title)
                 ORDER BY s.occurred_at DESC LIMIT 40",
            )?;
            query
                .query_map([], |row| {
                    Ok(serde_json::json!({"screenshot_id": row.get::<_, i64>(0)?, "occurred_at": row.get::<_, i64>(1)?,
                                          "title": row.get::<_, String>(2)?, "app": row.get::<_, String>(3)?}))
                })?
                .collect()
        })?)
    }

    /// Write one stored screenshot (already screened and blurred) to a PNG file.
    pub fn export_screenshot(&self, id: i64, target: &std::path::Path) -> SourceResult<()> {
        let image: Vec<u8> = self.read(|db| db.query_row("SELECT image FROM screenshots WHERE id = ?1", [id], |row| row.get(0)))?;
        std::fs::write(target, image)?;
        Ok(())
    }

    /// Regions that apply to a window title.
    pub(crate) fn blur_regions_for(&self, title: &str) -> SourceResult<Vec<BlurRegion>> {
        let title = title.to_lowercase();
        Ok(self
            .blur_regions()?
            .into_iter()
            .filter(|region| !title.is_empty() && title.contains(&region.title.to_lowercase()))
            .collect())
    }
}

/// Pixelate regions of an RGB(A) PNG in blocks coarse enough that text cannot be read back.
/// Returns the re-encoded PNG, or None when the image cannot be decoded.
pub(crate) fn apply(png_bytes: &[u8], regions: &[BlurRegion]) -> Option<Vec<u8>> {
    if regions.is_empty() {
        return Some(png_bytes.to_vec());
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    let channels = info.color_type.samples();
    let (width, height) = (info.width as usize, info.height as usize);
    for region in regions {
        let left = (region.x * width as f64).floor().clamp(0.0, width as f64) as usize;
        let top = (region.y * height as f64).floor().clamp(0.0, height as f64) as usize;
        let right = ((region.x + region.width) * width as f64).ceil().clamp(0.0, width as f64) as usize;
        let bottom = ((region.y + region.height) * height as f64).ceil().clamp(0.0, height as f64) as usize;
        if right <= left || bottom <= top {
            continue;
        }
        // Blocks of at least 16 px, larger for large regions, each filled with its mean colour.
        let block = ((right - left).min(bottom - top) / 6).max(16);
        let mut y = top;
        while y < bottom {
            let y_end = (y + block).min(bottom);
            let mut x = left;
            while x < right {
                let x_end = (x + block).min(right);
                let mut sum = [0u64; 4];
                let count = ((y_end - y) * (x_end - x)) as u64;
                for row in y..y_end {
                    for column in x..x_end {
                        let at = (row * width + column) * channels;
                        for channel in 0..channels {
                            sum[channel] += u64::from(pixels[at + channel]);
                        }
                    }
                }
                for row in y..y_end {
                    for column in x..x_end {
                        let at = (row * width + column) * channels;
                        for channel in 0..channels {
                            pixels[at + channel] = (sum[channel] / count) as u8;
                        }
                    }
                }
                x = x_end;
            }
            y = y_end;
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, info.width, info.height);
        encoder.set_color(info.color_type);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&pixels).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkerboard(width: u32, height: u32) -> Vec<u8> {
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let value = if (x + y) % 2 == 0 { 0 } else { 255 };
                rgb.extend_from_slice(&[value, value, value]);
            }
        }
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, width, height);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().unwrap().write_image_data(&rgb).unwrap();
        }
        png
    }

    fn decode(png_bytes: &[u8]) -> Vec<u8> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png_bytes)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut pixels).unwrap();
        pixels
    }

    #[test]
    fn regions_are_pixelated_and_the_rest_is_untouched() {
        let source = checkerboard(64, 64);
        let region = BlurRegion { id: 1, title: "t".into(), x: 0.0, y: 0.0, width: 0.5, height: 1.0 };
        let blurred = decode(&apply(&source, &[region]).unwrap());
        let original = decode(&source);
        // Left half: the checkerboard averages to mid grey.
        let left = &blurred[(10 * 64 + 5) * 3..(10 * 64 + 5) * 3 + 3];
        assert!(left.iter().all(|&value| (120..=135).contains(&value)), "{left:?}");
        // Right half: identical to the source.
        let at = (10 * 64 + 50) * 3;
        assert_eq!(&blurred[at..at + 3], &original[at..at + 3]);
    }

    #[test]
    fn rules_persist_and_match_titles_case_insensitively() {
        let directory = tempfile::tempdir().unwrap();
        let record = Record::open(&directory.path().join("record.db")).unwrap();
        let id = record.add_blur_region("Online Banking", 0.1, 0.2, 0.5, 0.3).unwrap();
        assert!(record.add_blur_region("", 0.0, 0.0, 0.5, 0.5).is_err());
        assert!(record.add_blur_region("x", 0.8, 0.0, 0.5, 0.5).is_err());
        assert_eq!(record.blur_regions_for("online banking - Firefox").unwrap().len(), 1);
        assert!(record.blur_regions_for("Harbour notes").unwrap().is_empty());
        assert!(record.blur_candidates().unwrap().is_empty());
        assert!(record.remove_blur_region(id).unwrap());
        assert!(record.blur_regions().unwrap().is_empty());
    }
}
