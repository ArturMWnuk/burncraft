//! Obiekt obrazu w dokumencie i w `.bcraft` (ADR 0017 §1, §2).

use crate::bcraft::{from_bytes, to_bytes, Extras};
use crate::*;

/// Sygnatura PNG i dowolna treść: bc-doc nie dekoduje obrazów.
fn png(n: u8) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    v.extend([n; 100]);
    v
}

fn doc() -> (Document, ObjectId, String) {
    let mut d = Document::new("t");
    let source = d.add_image(png(1).into()).unwrap();
    let id = d
        .add(
            0,
            Kind::Image {
                source: source.clone(),
                w: 40.0,
                h: 30.0,
                settings: ImageSettings::default(),
            },
        )
        .unwrap();
    (d, id, source)
}

#[test]
fn req_02_017_image_object_has_box_and_settings() {
    let (mut d, id, _) = doc();
    d.find_mut(id).unwrap().transform = [2.0, 0.0, 0.0, 1.0, 5.0, 7.0];
    let b = d.bbox_of(id).unwrap().unwrap();
    assert_eq!((b.x0, b.y0, b.x1, b.y1), (5.0, 7.0, 85.0, 37.0));
    assert_eq!(d.find(id).unwrap().kind.type_name(), "image");
    d.validate().unwrap();
    let Kind::Image { settings, .. } = &mut d.find_mut(id).unwrap().kind else {
        panic!()
    };
    assert_eq!(settings.mode, ImageMode::Dither);
    settings.gamma = 0.0;
    assert!(d.validate().is_err(), "gamma > 0");
}

#[test]
fn image_settings_ranges() {
    let ok = ImageSettings::default();
    ok.validate().unwrap();
    let bad = |f: fn(&mut ImageSettings)| {
        let mut s = ImageSettings::default();
        f(&mut s);
        assert!(s.validate().is_err(), "{s:?}");
    };
    bad(|s| s.brightness = 101.0);
    bad(|s| s.contrast = -101.0);
    bad(|s| s.gamma = f64::NAN);
    bad(|s| s.dpi = Some(0.0));
    bad(|s| s.crop = Some([0, 0, 0, 5]));
    bad(|s| {
        s.mask = Some(ImageMask {
            d: "xyz".into(),
            invert: false,
        })
    });
}

#[test]
fn req_02_048_images_embedded_in_bcraft() {
    let (mut d, _, source) = doc();
    assert!(source.ends_with(".png"));
    // ta sama treść = to samo miejsce
    assert_eq!(d.add_image(png(1).into()).unwrap(), source);
    let mut tif = b"II*\0".to_vec();
    tif.extend([7; 50]);
    let t = d.add_image(tif.clone().into()).unwrap();
    assert!(t.ends_with(".tif"));
    d.add(
        1,
        Kind::Image {
            source: t.clone(),
            w: 1.0,
            h: 1.0,
            settings: ImageSettings::default(),
        },
    )
    .unwrap();
    // obraz bez obiektu nie trafia do pliku
    let unused = d.add_image(png(9).into()).unwrap();
    assert!(
        d.add_image(b"GIF89a".to_vec().into()).is_err(),
        "tylko PNG i TIFF"
    );
    let bytes = to_bytes(&d, &Extras::default()).unwrap();
    let (back, _) = from_bytes(&bytes).unwrap();
    assert_eq!(&*back.images[&source], &png(1)[..]);
    assert_eq!(&*back.images[&t], &tif[..]);
    assert!(!back.images.contains_key(&unused));
    assert_eq!(back.objects, d.objects);
}

#[test]
fn tampered_image_is_dropped() {
    let (mut d, _, source) = doc();
    d.images.insert(source.clone(), png(2).into());
    let (back, _) = from_bytes(&to_bytes(&d, &Extras::default()).unwrap()).unwrap();
    assert!(
        !back.images.contains_key(&source),
        "skrót treści nie zgadza się z nazwą"
    );
    assert_eq!(back.objects.len(), 1);
}

#[test]
fn undo_history_shares_image_data() {
    let (d, _, source) = doc();
    let copy = d.clone();
    assert!(std::sync::Arc::ptr_eq(
        &d.images[&source],
        &copy.images[&source]
    ));
}
