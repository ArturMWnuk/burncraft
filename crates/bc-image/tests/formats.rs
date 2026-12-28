//! Import, osadzanie i eksport plików obrazów (ADR 0017 §2, §3).

use bc_image::{decode, embed, encode, ImageError, OutFormat};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use std::io::Cursor;

/// 4 × 2 px: góra czarny, biały, czerwony, szary; dół odwrotnie.
fn rgb() -> RgbImage {
    let c = [[0, 0, 0], [255, 255, 255], [255, 0, 0], [128, 128, 128]];
    RgbImage::from_fn(4, 2, |x, y| Rgb(c[if y == 0 { x } else { 3 - x } as usize]))
}

fn file(img: &DynamicImage, f: ImageFormat) -> Vec<u8> {
    let mut b = Cursor::new(Vec::new());
    img.write_to(&mut b, f).unwrap();
    b.into_inner()
}

fn gray(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let e = embed(bytes).unwrap();
    let d = decode(&e.data).unwrap();
    let v = (0..d.height)
        .flat_map(|y| (0..d.width).map(move |x| (x, y)))
        .map(|(x, y)| (d.at(x, y) >> 8) as u8)
        .collect();
    (d.width, d.height, v)
}

fn check_lossless(f: ImageFormat) {
    let (w, h, v) = gray(&file(&DynamicImage::ImageRgb8(rgb()), f));
    assert_eq!((w, h), (4, 2), "{f:?}");
    let red = v[2];
    assert!((40..100).contains(&red), "{f:?}: jasność czerwieni {red}");
    assert_eq!(v, [0, 255, red, 128, 128, red, 255, 0], "{f:?}");
}

#[test]
fn req_02_096_import_png() {
    let png = file(&DynamicImage::ImageRgb8(rgb()), ImageFormat::Png);
    // PNG trafia do projektu bajt w bajt
    assert_eq!(&*embed(&png).unwrap().data, &png[..]);
    check_lossless(ImageFormat::Png);
    // przezroczystość na białym tle: niewypalana
    let a = RgbaImage::from_fn(2, 1, |x, _| Rgba([0, 0, 0, if x == 0 { 0 } else { 255 }]));
    let (_, _, v) = gray(&file(&DynamicImage::ImageRgba8(a), ImageFormat::Png));
    assert_eq!(v, [255, 0]);
}

#[test]
fn req_02_097_import_jpg() {
    let img = RgbImage::from_fn(64, 32, |x, _| Rgb([if x < 32 { 0 } else { 255 }; 3]));
    let mut b = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, 95);
    enc.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(300));
    enc.encode_image(&img).unwrap();
    let e = embed(&b).unwrap();
    assert_eq!((e.width, e.height, e.bits), (64, 32, 8));
    let dpi = e.dpi.unwrap();
    assert!((dpi[0] - 300.0).abs() < 0.5, "{dpi:?}");
    assert!(e.data.starts_with(b"\x89PNG"), "osadzany jako PNG");
    let (_, _, v) = gray(&b);
    assert!(v[5] < 10 && v[60] > 245, "{} {}", v[5], v[60]);
}

#[test]
fn req_02_098_import_bmp() {
    check_lossless(ImageFormat::Bmp);
    let mut b = file(&DynamicImage::ImageRgb8(rgb()), ImageFormat::Bmp);
    b[38..42].copy_from_slice(&10000u32.to_le_bytes()); // 10 000 px/m = 254 DPI
    b[42..46].copy_from_slice(&10000u32.to_le_bytes());
    assert!((embed(&b).unwrap().dpi.unwrap()[0] - 254.0).abs() < 0.01);
}

#[test]
fn req_02_099_import_gif() {
    check_lossless(ImageFormat::Gif);
}

#[test]
fn req_02_102_import_webp() {
    check_lossless(ImageFormat::WebP);
}

/// Najprostszy TIFF: szarość, jeden pasek, rozdzielczość w cm.
fn tiff(w: u32, h: u32, bits: u16, data: &[u8], per_cm: u32) -> Vec<u8> {
    let mut b = b"II*\0".to_vec();
    let ifd = 8 + data.len() as u32 + (data.len() as u32 & 1);
    b.extend(ifd.to_le_bytes());
    b.extend(data);
    b.resize(ifd as usize, 0);
    let entries: [(u16, u16, u32); 11] = [
        (256, 4, w),
        (257, 4, h),
        (258, 3, u32::from(bits)),
        (259, 3, 1),
        (262, 3, 1),
        (273, 4, 8),
        (277, 3, 1),
        (278, 4, h),
        (279, 4, data.len() as u32),
        (282, 5, ifd + 2 + 12 * 13 + 4),
        (283, 5, ifd + 2 + 12 * 13 + 4),
    ];
    b.extend(13u16.to_le_bytes());
    for (tag, ty, v) in entries.into_iter().chain([(296, 3, 3), (339, 3, 1)]) {
        b.extend(tag.to_le_bytes());
        b.extend(ty.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(v.to_le_bytes());
    }
    b.extend(0u32.to_le_bytes());
    b.extend(per_cm.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b
}

#[test]
fn req_02_100_import_tiff_8bit() {
    check_lossless(ImageFormat::Tiff);
    let e = embed(&tiff(3, 2, 8, &[0, 10, 20, 30, 40, 255], 200)).unwrap();
    assert_eq!((e.width, e.height, e.bits), (3, 2, 8));
    assert!((e.dpi.unwrap()[0] - 508.0).abs() < 0.01);
    assert!(e.data.starts_with(b"\x89PNG"));
    let d = decode(&e.data).unwrap();
    assert_eq!(d.at(2, 1), 65535);
    assert_eq!(d.at(1, 0), 10 * 257);
}

#[test]
fn req_02_101_import_tiff_16bit_keeps_all_levels() {
    let v: [u16; 4] = [0, 1, 1000, 65535];
    let raw: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    let e = embed(&tiff(2, 2, 16, &raw, 100)).unwrap();
    assert_eq!(e.bits, 16);
    // osadzany jako TIFF 16-bit (REQ-02-048)
    assert!(e.data.starts_with(b"II") || e.data.starts_with(b"MM"));
    let d = decode(&e.data).unwrap();
    assert_eq!([d.at(0, 0), d.at(1, 0), d.at(0, 1), d.at(1, 1)], v);
}

#[test]
fn req_02_104_encode_png_jpg_bmp_tiff() {
    let px = [0u8, 255, 255, 0, 0, 255];
    for (f, ext) in [
        (OutFormat::Png, "png"),
        (OutFormat::Bmp, "bmp"),
        (OutFormat::Tiff, "tif"),
        (OutFormat::Jpeg, "jpg"),
    ] {
        let b = encode(&px, 3, 2, 254.0, f).unwrap();
        let back = image::load_from_memory(&b).unwrap().to_luma8();
        assert_eq!(back.dimensions(), (3, 2), "{ext}");
        if f != OutFormat::Jpeg {
            assert_eq!(back.into_raw(), px, "{ext}");
        }
        assert_eq!(OutFormat::from_ext(ext), Some(f));
        // rozdzielczość w pliku: wymiar w mm nie ginie w innym programie
        let dpi = embed(&b)
            .unwrap()
            .dpi
            .unwrap_or_else(|| panic!("{ext}: brak DPI"));
        assert!((dpi[0] - 254.0).abs() < 1.0, "{ext}: {dpi:?}");
    }
    assert_eq!(OutFormat::from_ext("xyz"), None);
}

#[test]
fn rejects_broken_and_huge_files() {
    assert!(matches!(
        embed(b"to nie obraz"),
        Err(ImageError::Unsupported(_))
    ));
    let png = file(&DynamicImage::ImageRgb8(rgb()), ImageFormat::Png);
    assert!(embed(&png[..png.len() / 2]).is_err());
    // nagłówek z ogromnym wymiarem: odmowa bez przydzielania pamięci
    let mut big = file(&DynamicImage::ImageRgb8(rgb()), ImageFormat::Bmp);
    big[18..22].copy_from_slice(&60000i32.to_le_bytes());
    big[22..26].copy_from_slice(&60000i32.to_le_bytes());
    assert!(matches!(embed(&big), Err(ImageError::TooLarge(_))));
}
