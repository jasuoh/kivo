//! What a tab shows before its title: the page's favicon, decoded from the `data:` URL the app
//! stores, or a tile with the first letter of the page's host (`docs/contracts/bridge.md`,
//! Trust: "decodes favicons with a size limit").

use std::io::Cursor;
use std::sync::Arc;

use base64::Engine as _;
use gpui::RenderImage;
use image::{ImageFormat, ImageReader, Limits};
use url::Url;

/// Largest favicon decoded, in bytes of PNG (the webview passes on at most 64 KiB).
pub const MAX_BYTES: usize = 64 * 1024;
/// Largest favicon edge decoded, in pixels (the webview asks CEF for at most 64).
pub const MAX_EDGE: u32 = 256;

/// The favicon in `data_url` as an image, or `None` if it is not a PNG `data:` URL, is larger
/// than [`MAX_BYTES`] or [`MAX_EDGE`], or does not decode.
///
/// Only PNG: the app re-encodes every favicon CEF downloaded (ICO, SVG, ...) as PNG, so the
/// chrome never parses another format and never renders a favicon as a document. The size is
/// checked before the pixels are allocated, so a small file cannot claim a huge image.
pub fn decode(data_url: &str) -> Option<Arc<RenderImage>> {
    const PREFIX: &str = "data:image/png;base64,";
    let head = data_url.get(..PREFIX.len())?;
    if !head.eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    let encoded = &data_url[PREFIX.len()..];
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let png = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    if png.len() > MAX_BYTES {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(png), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(u64::from(MAX_EDGE * MAX_EDGE * 8));
    reader.limits(limits);
    let mut pixels = reader.decode().ok()?.into_rgba8();
    // GPUI draws BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}

/// The letter on a tab's tile: the first letter or digit of the URL's parsed host (WHATWG,
/// punycode, `www.` dropped), upper case; a middle dot without one. Never from the user info
/// (`https://bank@evil.example/` shows "E") or anything else a page put in the URL.
pub fn tile_letter(url: &str) -> String {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    host.trim_start_matches("www.")
        .chars()
        .find(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "\u{00b7}".into())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{ImageEncoder, codecs::png::PngEncoder};

    fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let pixels: Vec<u8> = rgba.repeat((width * height) as usize);
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(&pixels, width, height, image::ExtendedColorType::Rgba8)
            .unwrap();
        out
    }

    /// A valid favicon `data:` URL, as the app stores it.
    pub(crate) fn png_data_url(width: u32, height: u32) -> String {
        data_url("image/png", &png(width, height, [200, 40, 40, 255]))
    }

    fn data_url(mime: &str, bytes: &[u8]) -> String {
        format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    }

    #[test]
    fn decodes_a_png_favicon_as_bgra() {
        let image = decode(&data_url("image/png", &png(16, 8, [10, 20, 30, 255]))).unwrap();
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (16, 8));
        assert_eq!(&image.as_bytes(0).unwrap()[..4], &[30, 20, 10, 255]);
    }

    #[test]
    fn the_prefix_is_case_insensitive() {
        let url = data_url("image/png", &png(4, 4, [0; 4])).replacen(
            "data:image/png",
            "DATA:Image/PNG",
            1,
        );
        assert!(decode(&url).is_some());
    }

    #[test]
    fn other_formats_are_never_decoded() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
        assert!(decode(&data_url("image/svg+xml", svg)).is_none());
        // A PNG under another type is refused too: the chrome only takes what the app wrote.
        assert!(decode(&data_url("image/x-icon", &png(4, 4, [0; 4]))).is_none());
        assert!(decode(&data_url("text/html", b"<b>x</b>")).is_none());
        assert!(decode("https://example.org/favicon.png").is_none());
        assert!(decode("").is_none());
    }

    #[test]
    fn broken_data_is_refused() {
        assert!(decode("data:image/png;base64,not base64!").is_none());
        assert!(decode(&data_url("image/png", b"\x89PNG\r\n\x1a\nbroken")).is_none());
        assert!(decode(&data_url("image/png", b"<svg/>")).is_none());
    }

    #[test]
    fn large_files_and_huge_images_are_refused() {
        assert!(
            decode(&data_url(
                "image/png",
                &png(MAX_EDGE, MAX_EDGE, [1, 2, 3, 4])
            ))
            .is_some()
        );
        assert!(decode(&data_url("image/png", &png(MAX_EDGE + 1, 1, [0; 4]))).is_none());
        assert!(decode(&data_url("image/png", &vec![0u8; MAX_BYTES + 1])).is_none());
        // A tiny file that claims 60000 × 60000 pixels: refused before allocating them.
        let mut bomb = png(1, 1, [0; 4]);
        bomb[16..20].copy_from_slice(&60_000u32.to_be_bytes());
        bomb[20..24].copy_from_slice(&60_000u32.to_be_bytes());
        assert!(decode(&data_url("image/png", &bomb)).is_none());
    }

    #[test]
    fn the_tile_letter_comes_from_the_parsed_host() {
        assert_eq!(tile_letter("https://www.example.org/a"), "E");
        assert_eq!(tile_letter("http://news.example.org:8080/"), "N");
        // User info never shows (#77).
        assert_eq!(tile_letter("https://bank.example.com@evil.example/"), "E");
        assert_eq!(tile_letter("https://bank:secret@127.0.0.1:3056/"), "1");
        // IDN: the punycode host, as the address is stored and shown.
        assert_eq!(tile_letter("https://xn--bcher-kva.example/"), "X");
        assert_eq!(tile_letter("https://bücher.example/"), "X");
        // IPv6: the first digit inside the brackets.
        assert_eq!(tile_letter("http://[::1]:3000/"), "1");
        assert_eq!(tile_letter("http://[fe80::1]/"), "F");
        // No host.
        assert_eq!(tile_letter("about:blank"), "\u{00b7}");
        assert_eq!(tile_letter("not a url"), "\u{00b7}");
    }
}
