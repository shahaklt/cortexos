//! Native Windows OCR (Windows.Media.Ocr), so screenshots can be secret-screened and indexed
//! without installing anything. Uses the languages in the user's profile; nothing leaves the
//! machine.

use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// Whether an OCR engine exists for the user's profile languages.
pub(crate) fn available() -> bool {
    OcrEngine::TryCreateFromUserProfileLanguages().is_ok()
}

/// Recognise text in a PNG. None when the image cannot be decoded or no engine is available.
pub(crate) fn recognise_png(png_bytes: &[u8]) -> Option<String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    let mut reader = decoder.read_info().ok()?;
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).ok()?;
    let (width, height) = (info.width, info.height);
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Indexed => return None,
    };
    if info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    // SoftwareBitmap wants BGRA8.
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for pixel in buffer[..info.buffer_size()].chunks_exact(channels) {
        let (r, g, b) = match channels {
            1 | 2 => (pixel[0], pixel[0], pixel[0]),
            _ => (pixel[0], pixel[1], pixel[2]),
        };
        bgra.extend_from_slice(&[b, g, r, 255]);
    }
    recognise_bgra(&bgra, width, height)
}

pub(crate) fn recognise_bgra(bgra: &[u8], width: u32, height: u32) -> Option<String> {
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().ok()?;
    let limit = OcrEngine::MaxImageDimension().ok()?;
    if width == 0 || height == 0 || width > limit || height > limit {
        return None;
    }
    let buffer = CryptographicBuffer::CreateFromByteArray(bgra).ok()?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width as i32, height as i32).ok()?;
    let result = engine.RecognizeAsync(&bitmap).ok()?.get().ok()?;
    Some(result.Text().ok()?.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draw text with GDI into a white 32-bit bitmap and return its BGRA pixels.
    fn render(text: &str, width: i32, height: i32) -> Vec<u8> {
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::*;
        // SAFETY: a private memory DC and DIB, released before returning.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let previous = SelectObject(memory, bitmap);
            let font = CreateFontW(48, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, "Arial".encode_utf16().chain(std::iter::once(0)).collect::<Vec<_>>().as_ptr());
            let old_font = SelectObject(memory, font);
            let mut rect = RECT { left: 0, top: 0, right: width, bottom: height };
            let white = CreateSolidBrush(0x00FF_FFFF);
            FillRect(memory, &rect, white);
            SetTextColor(memory, 0);
            SetBkMode(memory, 1);
            let mut wide: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(memory, wide.as_mut_ptr(), wide.len() as i32, &mut rect, 0x0001 | 0x0004 | 0x0020);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            GetDIBits(memory, bitmap, 0, height as u32, pixels.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
            SelectObject(memory, old_font);
            SelectObject(memory, previous);
            DeleteObject(font);
            DeleteObject(white);
            DeleteObject(bitmap);
            DeleteDC(memory);
            ReleaseDC(std::ptr::null_mut(), screen);
            for pixel in pixels.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
            pixels
        }
    }

    #[test]
    fn rendered_text_is_recognised() {
        if !available() {
            return;
        }
        let pixels = render("harbour sensor calibration", 900, 120);
        let text = recognise_bgra(&pixels, 900, 120).unwrap().to_lowercase();
        assert!(text.contains("harbour") && text.contains("calibration"), "recognised: {text}");
    }

    #[test]
    fn blank_images_recognise_to_empty_text() {
        if !available() {
            return; // No OCR language pack on this machine.
        }
        let white = vec![255u8; 64 * 32 * 4];
        assert_eq!(recognise_bgra(&white, 64, 32).as_deref(), Some(""));
    }
}
