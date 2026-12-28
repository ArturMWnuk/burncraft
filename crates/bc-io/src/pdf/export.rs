//! Eksport PDF: jedna strona wielkości obszaru roboczego, warstwy jako warstwy PDF.

use std::io::Write;

use bc_doc::Document;
use bc_geom::{Affine, PathEl, Point};
use pdf_writer::{Content, Filter, Name, Pdf, Rect, Ref, TextStr};

use crate::{export_leaves, ExportOptions, IoError};

/// Najdłuższy bok strony w jednostkach strony (limit starszych czytników).
const MAX_SIDE: f64 = 14_400.0;

fn deflate(data: &[u8]) -> Result<Vec<u8>, IoError> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(data)
        .and_then(|()| e.finish())
        .map_err(|e| IoError::Io(e.to_string()))
}

fn rgb(color: &str) -> [f32; 3] {
    let v = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0);
    [16, 8, 0].map(|s| ((v >> s) & 255) as f32 / 255.0)
}

pub fn export(doc: &Document, opt: &ExportOptions) -> Result<Vec<u8>, IoError> {
    let (w, h) = (
        doc.workspace.width / super::MM,
        doc.workspace.height / super::MM,
    );
    let unit = (w.max(h) / MAX_SIDE).ceil().max(1.0);
    let (w, h) = (w / unit, h / unit);
    let to_page = Affine::scale(1.0 / super::MM / unit);

    let mut pdf = Pdf::new();
    let mut next = 0;
    let mut id = || {
        next += 1;
        Ref::new(next)
    };
    let (catalog, tree, page, content, info) = (id(), id(), id(), id(), id());

    let leaves = export_leaves(doc, opt)?;
    let layers: Vec<_> = doc
        .layers
        .iter()
        .filter(|l| leaves.iter().any(|(o, _)| o.layer == l.index))
        .map(|l| (l, id()))
        .collect();
    let mut c = Content::new();
    let mut images = Vec::new();
    c.set_line_width((0.1 / super::MM / unit) as f32);
    // obrazy pod kształtami
    for with_images in [true, false] {
        for (l, _) in &layers {
            let mine: Vec<_> = leaves
                .iter()
                .filter(|(o, _)| o.layer == l.index)
                .filter(|(o, _)| matches!(o.kind, bc_doc::Kind::Image { .. }) == with_images)
                .collect();
            if mine.is_empty() {
                continue;
            }
            let layer = format!("L{}", l.index);
            c.begin_marked_content_with_properties(Name(b"OC"))
                .properties_named(Name(layer.as_bytes()));
            if with_images {
                for (o, a) in mine {
                    let Some((px, iw, ih, [ow, oh])) = crate::svg::flat_image(doc, o)? else {
                        continue;
                    };
                    let name = format!("I{}", images.len());
                    let m = to_page * *a * Affine::scale_non_uniform(ow, oh);
                    c.save_state();
                    c.transform(m.as_coeffs().map(|v| v as f32));
                    c.x_object(Name(name.as_bytes()));
                    c.restore_state();
                    images.push((name, id(), deflate(&px)?, iw, ih));
                }
            } else {
                let [r, g, b] = rgb(&l.color);
                c.set_stroke_rgb(r, g, b);
                for (o, a) in mine {
                    let mut p = o.local_path()?;
                    p.apply_affine(to_page * *a);
                    draw(&mut c, p.elements());
                }
            }
            c.end_marked_content();
        }
    }
    let stream = deflate(&c.finish())?;

    {
        let mut cat = pdf.catalog(catalog);
        cat.pages(tree);
        if !layers.is_empty() {
            let mut oc = cat.insert(Name(b"OCProperties")).dict();
            oc.insert(Name(b"OCGs"))
                .array()
                .items(layers.iter().map(|(_, r)| *r));
            let mut d = oc.insert(Name(b"D")).dict();
            d.insert(Name(b"Order"))
                .array()
                .items(layers.iter().map(|(_, r)| *r));
            d.pair(Name(b"Name"), TextStr("BurnCraft"));
        }
    }
    pdf.pages(tree).kids([page]).count(1);
    {
        let mut p = pdf.page(page);
        p.media_box(Rect::new(0.0, 0.0, w as f32, h as f32));
        if unit > 1.0 {
            p.user_unit(unit as f32);
        }
        p.parent(tree).contents(content);
        let mut res = p.resources();
        if !images.is_empty() {
            let mut x = res.x_objects();
            for (n, r, ..) in &images {
                x.pair(Name(n.as_bytes()), *r);
            }
        }
        if !layers.is_empty() {
            let mut d = res.insert(Name(b"Properties")).dict();
            for (l, r) in &layers {
                d.pair(Name(format!("L{}", l.index).as_bytes()), *r);
            }
        }
    }
    for (l, r) in &layers {
        let mut d = pdf.indirect(*r).dict();
        d.pair(Name(b"Type"), Name(b"OCG"));
        d.pair(Name(b"Name"), TextStr(&l.name));
    }
    for (_, r, data, iw, ih) in &images {
        let mut x = pdf.image_xobject(*r, data);
        x.filter(Filter::FlateDecode);
        x.width(*iw as i32).height(*ih as i32);
        x.color_space().device_gray();
        x.bits_per_component(8);
    }
    pdf.stream(content, &stream).filter(Filter::FlateDecode);
    pdf.document_info(info)
        .title(TextStr(&doc.name))
        .producer(TextStr(concat!("BurnCraft ", env!("CARGO_PKG_VERSION"))));
    Ok(pdf.finish())
}

fn draw(c: &mut Content, els: &[PathEl]) {
    let f = |p: Point| (p.x as f32, p.y as f32);
    let mut at = Point::ZERO;
    for e in els {
        match *e {
            PathEl::MoveTo(p) => {
                let (x, y) = f(p);
                c.move_to(x, y);
                at = p;
            }
            PathEl::LineTo(p) => {
                let (x, y) = f(p);
                c.line_to(x, y);
                at = p;
            }
            PathEl::QuadTo(q, p) => {
                let (a, b) = (at + (q - at) * (2.0 / 3.0), p + (q - p) * (2.0 / 3.0));
                let ((x1, y1), (x2, y2), (x, y)) = (f(a), f(b), f(p));
                c.cubic_to(x1, y1, x2, y2, x, y);
                at = p;
            }
            PathEl::CurveTo(a, b, p) => {
                let ((x1, y1), (x2, y2), (x, y)) = (f(a), f(b), f(p));
                c.cubic_to(x1, y1, x2, y2, x, y);
                at = p;
            }
            PathEl::ClosePath => {
                c.close_path();
            }
        }
    }
    if !els.is_empty() {
        c.stroke();
    }
}
