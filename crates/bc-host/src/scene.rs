//! Scena dla kanwy GUI: polilinie obiektów we współrzędnych świata (mm),
//! warstwy, zaznaczenie, karty dokumentów i historia (`gui.scene`).

use base64::Engine;
use bc_commands::Workbench;
use bc_geom::{Affine, BezPath, PathEl, Point};
use serde_json::{json, Value};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

/// Punkty przyciągania ścieżki (płaskie tablice x,y): węzły w numeracji
/// poleceń `node.*` (bc_geom::nodes) i środki segmentów (t = 0,5).
fn snap_points(p: &BezPath, nodes: &mut Vec<f64>, mids: &mut Vec<f64>) {
    let push = |v: &mut Vec<f64>, q: Point| {
        v.push(q.x);
        v.push(q.y);
    };
    for c in bc_geom::nodes::contours(p) {
        let n = c.nodes.len();
        for nd in &c.nodes {
            push(nodes, nd.p);
        }
        let segs = if c.closed { n } else { n - 1 };
        for i in 0..segs {
            let (a, b) = (&c.nodes[i], &c.nodes[(i + 1) % n]);
            let (p0, p3) = (a.p.to_vec2(), b.p.to_vec2());
            let p1 = a.hout.unwrap_or(a.p).to_vec2();
            let p2 = b.hin.unwrap_or(b.p).to_vec2();
            push(mids, ((p0 + p1 * 3.0 + p2 * 3.0 + p3) / 8.0).to_point());
        }
    }
}

/// Węzeł drzewa obiektów (panel Obiekty, REQ-02-040).
fn tree_node(o: &bc_doc::Object) -> Value {
    let kind = serde_json::to_value(&o.kind)
        .ok()
        .and_then(|v| v.get("type").cloned())
        .unwrap_or(Value::Null);
    json!({
        "id": o.id, "name": o.name, "type": kind, "layer": o.layer,
        "visible": o.visible, "locked": o.locked, "helper": o.helper,
        "tags": o.tags, "note": o.note,
        "children": o.children().iter().map(tree_node).collect::<Vec<_>>(),
    })
}

/// Parametry kształtu parametrycznego (okno Właściwości kształtu, REQ-03-047);
/// `null` dla ścieżek, grup, tablic i klonów.
fn shape_params(k: &bc_doc::Kind) -> Value {
    use bc_doc::Kind::*;
    if !matches!(
        k,
        Rect { .. } | Ellipse { .. } | Polygon { .. } | Star { .. } | Arc { .. }
    ) {
        return Value::Null;
    }
    let mut v = serde_json::to_value(k).unwrap_or(Value::Null);
    if let Some(m) = v.as_object_mut() {
        m.remove("type");
    }
    v
}

/// Czy elementy grupy mają własne ustawienia cięcia (np. płytka testowa).
fn cut_inside(o: &bc_doc::Object) -> bool {
    o.children()
        .iter()
        .any(|c| c.cut.is_some() || cut_inside(c))
}

/// Bok kafelka obrazu w pikselach (`gui.image_tile`).
pub const TILE: u32 = 512;

/// Kafelek (x, y) poziomu piramidy: szarość 8 bitów, base64.
pub fn image_tile(source: &str, data: &[u8], level: u64, x: u64, y: u64) -> Result<Value, String> {
    let d = bc_image::decode_cached(source, data).map_err(|e| e.to_string())?;
    let level = usize::try_from(level).unwrap_or(usize::MAX);
    if level >= d.level_count() {
        return Err(format!("obraz nie ma poziomu {level}"));
    }
    let (w, h) = d.level_size(level);
    let at = |v: u64, max: u32| {
        u32::try_from(v)
            .ok()
            .and_then(|v| v.checked_mul(TILE))
            .filter(|v| *v < max)
            .ok_or_else(|| format!("brak kafelka {x}, {y}"))
    };
    let t = d.level_tile(level, at(x, w)?, at(y, h)?, TILE, TILE);
    Ok(json!({"w": t.w, "h": t.h, "data": B64.encode(&t.px)}))
}

/// Dane do rysowania obrazu: transformacja do świata, korekty i maska.
fn drawn_image(doc: &bc_doc::Document, o: &bc_doc::Object, a: Affine) -> Option<Value> {
    let bc_doc::Kind::Image {
        source,
        w,
        h,
        settings,
    } = &o.kind
    else {
        return None;
    };
    let d = doc
        .images
        .get(source)
        .and_then(|d| bc_image::decode_cached(source, d).ok())?;
    // poziomy dla okna: ostatni mieści się w jednym kafelku
    let levels = (0..d.level_count())
        .position(|l| {
            let (w, h) = d.level_size(l);
            w <= TILE && h <= TILE
        })
        .map_or(d.level_count(), |l| l + 1);
    let mask = settings.mask.as_ref().map(|m| {
        let polys: Vec<Vec<f64>> = bc_geom::parse_svg_path(&m.d)
            .map(|p| bc_geom::flatten(&p, 0.02))
            .unwrap_or_default()
            .iter()
            .map(|q| q.iter().flat_map(|p| [r4(p.x), r4(p.y)]).collect())
            .collect();
        json!({"polygons": polys, "invert": m.invert})
    });
    Some(json!({
        "id": o.id, "layer": o.layer, "source": source,
        "size": [d.width, d.height], "levels": levels,
        "w": w, "h": h, "matrix": a.as_coeffs(),
        "crop": settings.crop.unwrap_or([0, 0, d.width, d.height]),
        "mirror": [settings.mirror_x, settings.mirror_y],
        "lut": B64.encode(bc_image::tone_lut(settings, Some(&d))),
        "mask": mask,
    }))
}

/// Współrzędna zaokrąglona do 0,1 µm — krótszy JSON sceny (dokładne wartości
/// węzłów do edycji daje `node.list`).
fn r4(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

/// Skrót wszystkiego, co klient rysuje dla obiektu: geometria w świecie
/// (także klonów i tablic), warstwy, flagi, nazwa, tolerancja spłaszczania.
fn object_hash(
    o: &bc_doc::Object,
    paths: &[(u8, bc_doc::ObjectId, BezPath)],
    images: &[(&bc_doc::Object, Affine)],
    tolerance: f64,
) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tolerance.to_bits().hash(&mut h);
    (o.layer, o.visible, o.locked, o.helper, &o.name, &o.note).hash(&mut h);
    shape_params(&o.kind).to_string().hash(&mut h);
    (o.cut.map(|c| c.describe()), cut_inside(o)).hash(&mut h);
    for v in o.transform {
        v.to_bits().hash(&mut h);
    }
    for (o, a) in images {
        serde_json::to_string(&o.kind)
            .unwrap_or_default()
            .hash(&mut h);
        a.as_coeffs().map(f64::to_bits).hash(&mut h);
    }
    for (layer, id, p) in paths {
        (layer, id).hash(&mut h);
        for el in p.elements() {
            let pts: &[Point] = match el {
                PathEl::MoveTo(a) | PathEl::LineTo(a) => std::slice::from_ref(a),
                PathEl::QuadTo(a, b) => &[*a, *b],
                PathEl::CurveTo(a, b, c) => &[*a, *b, *c],
                PathEl::ClosePath => &[],
            };
            pts.len().hash(&mut h);
            for q in pts {
                (q.x.to_bits(), q.y.to_bits()).hash(&mut h);
            }
        }
    }
    format!("{:016x}", h.finish())
}

/// Wybrane urządzenie: sterownik, płyta K40 i regulacja mocy (PWM). Bez PWM (K40 M2 Nano,
/// Moshi) GUI wyłącza pole mocy z komunikatem (REQ-13-045).
fn device_info(s: &bc_commands::Session) -> Value {
    let Some(name) = &s.device else {
        return Value::Null;
    };
    let m = s.machines.lock().expect("urządzenia");
    let Some(p) = m
        .connected_profile(name)
        .cloned()
        .or_else(|| m.profile(name))
    else {
        return Value::Null;
    };
    json!({
        "name": p.name,
        "driver": p.driver,
        "board": match p.driver.as_str() {
            "lihuiyu" => Some(p.k40_settings().board.name()),
            "moshi" => Some("Moshi MS10105"),
            _ => None,
        },
        "pwm": p.pwm(),
    })
}

/// Scena. `have` (id → skrót) z poprzedniego pobrania: obiekty o tym samym
/// skrócie przychodzą jako `{id, hash, same: true}` bez geometrii (REQ-16-006 —
/// zmiana jednego obiektu w dużym dokumencie nie przesyła całej sceny).
pub fn build(
    bench: &Workbench,
    revision: u64,
    tolerance: f64,
    have: Option<&serde_json::Map<String, Value>>,
    have_tree: Option<&str>,
) -> Value {
    let s = bench.active();
    let tree: Value = s
        .doc
        .objects
        .iter()
        .map(tree_node)
        .collect::<Vec<_>>()
        .into();
    let tree_hash = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        tree.to_string().hash(&mut h);
        format!("{:016x}", h.finish())
    };
    let doc = &s.doc;
    let objects: Vec<Value> = doc
        .objects
        .iter()
        .map(|o| {
            let mut paths = Vec::new();
            let mut error = None;
            if let Err(e) = o.world_paths(doc, Affine::IDENTITY, &mut paths) {
                error = Some(e.to_string());
            }
            let mut images = doc.leaves_of(o.id).unwrap_or_default();
            images.retain(|(l, _)| matches!(l.kind, bc_doc::Kind::Image { .. }));
            let hash = object_hash(o, &paths, &images, tolerance);
            if have
                .and_then(|m| m.get(&o.id.to_string()))
                .and_then(Value::as_str)
                == Some(hash.as_str())
            {
                // klient zna skrót — wystarczy id
                return json!({"id": o.id, "same": true});
            }
            let mut polylines = Vec::new();
            let mut layers = Vec::new();
            let mut closed = Vec::new();
            let mut bbox: Option<[f64; 4]> = None;
            let mut nodes = Vec::new();
            let mut mids = Vec::new();
            for (layer, _, p) in &paths {
                snap_points(p, &mut nodes, &mut mids);
                for poly in bc_geom::flatten(p, tolerance) {
                    let mut flat = Vec::with_capacity(poly.len() * 2);
                    for pt in &poly {
                        flat.push(r4(pt.x));
                        flat.push(r4(pt.y));
                        let b = bbox.get_or_insert([pt.x, pt.y, pt.x, pt.y]);
                        b[0] = b[0].min(pt.x);
                        b[1] = b[1].min(pt.y);
                        b[2] = b[2].max(pt.x);
                        b[3] = b[3].max(pt.y);
                    }
                    let is_closed = poly.len() > 2
                        && poly
                            .first()
                            .zip(poly.last())
                            .is_some_and(|(a, b)| a.distance(*b) < 1e-9);
                    closed.push(is_closed);
                    polylines.push(flat);
                    layers.push(*layer);
                }
            }
            let kind = serde_json::to_value(&o.kind)
                .ok()
                .and_then(|v| v.get("type").cloned())
                .unwrap_or(Value::Null);
            let nodes: Vec<f64> = nodes.into_iter().map(r4).collect();
            let mids: Vec<f64> = mids.into_iter().map(r4).collect();
            let images: Vec<Value> = images
                .iter()
                .filter_map(|(l, a)| drawn_image(doc, l, *a))
                .collect();
            let own = matches!(o.kind, bc_doc::Kind::Image { .. });
            json!({
                "image": if own { images.first().cloned() } else { None }, "images": images,
                "id": o.id, "hash": hash, "name": o.name, "type": kind, "layer": o.layer,
                "visible": o.visible, "locked": o.locked, "helper": o.helper,
                "note": o.note, "transform": o.transform, "bbox": bbox,
                "polylines": polylines, "polyline_layers": layers, "closed": closed,
                "nodes": nodes, "mids": mids, "error": error,
                "params": shape_params(&o.kind),
                "cut": o.cut.map(|c| c.describe()),
                "cut_children": cut_inside(o),
            })
        })
        .collect();
    let docs: Vec<Value> = bench
        .docs
        .iter()
        .map(|d| json!({"name": d.doc.name, "path": d.path, "dirty": d.dirty}))
        .collect();
    json!({
        "revision": revision,
        "name": doc.name,
        "workspace": [doc.workspace.width, doc.workspace.height],
        "layers": doc.layers,
        "objects": objects,
        // drzewo tylko po zmianie (klient podaje skrót poprzedniego w `have_tree`)
        "tree": if have_tree == Some(tree_hash.as_str()) { Value::Null } else { tree },
        "tree_hash": tree_hash,
        "selection": s.selection,
        "notes": doc.notes,
        "note_images": doc.note_images.iter()
            .map(|(name, data)| json!({"name": name, "size": data.len()}))
            .collect::<Vec<_>>(),
        "docs": docs,
        "device": device_info(s),
        "camera_overlay": camera_overlay(&s.cameras),
        // czynna korekta położenia zadania albo null
        "correction": s.correction(),
        // obrotnica albo podajnik, mapa wysokości i nazwy dwóch laserów (ADR 0024)
        "rotary": rotary(doc),
        "height_map": s.height.map.is_some(),
        "sources": doc.gcode.laser2.enabled.then(|| [doc.gcode.laser2.source(0), doc.gcode.laser2.source(1)]),
        "active": bench.active,
        "history": {
            "undo": s.history.undo_labels(),
            "redo": s.history.redo_labels(),
        },
    })
}

/// Czynna obrotnica albo podajnik; `jog` = maszyna może nimi poruszyć.
fn rotary(doc: &bc_doc::Document) -> Value {
    if doc.rotary.enabled {
        json!({"kind": "rotary", "axis": doc.rotary.axis, "jog": true})
    } else if doc.feeder.enabled {
        json!({"kind": "feeder", "axis": doc.feeder.axis,
               "jog": doc.feeder.axis != bc_doc::FeederAxis::Manual})
    } else {
        Value::Null
    }
}

/// Obraz stołu pod projektem: numer wersji (sam obraz podaje `gui.camera_overlay`), obszar i
/// wygląd; `null` = nie ma obrazu.
pub(crate) fn camera_overlay(rig: &bc_commands::camera::RigHandle) -> Value {
    match bc_commands::camera::overlay_state(rig) {
        None => Value::Null,
        Some(o) => {
            json!({"version": o.version, "bbox": o.bbox, "visible": o.visible, "opacity": o.opacity})
        }
    }
}
