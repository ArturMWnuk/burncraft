//! bc-segment — maska pierwszego planu z lokalnego modelu ONNX (ADR 0021 §4).
//!
//! Domyślny model to U²-Net „p” dołączony do programu. Obraz nie opuszcza komputera.

mod resize;

use std::sync::{Arc, Mutex, OnceLock};

use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::{InferenceFact, InferenceModel};

/// Nazwa modułu, używana przez `burncraft-cli version`.
pub const MODULE: &str = "bc-segment";

/// Nazwa dołączonego modelu.
pub const BUILTIN: &str = "u2netp";
static U2NETP: &[u8] = include_bytes!("../data/u2netp.onnx");

/// Największy plik modelu użytkownika.
pub const MAX_MODEL: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SegmentError {
    #[error("nieobsługiwany model: {0}")]
    Model(String),
    #[error("model nie policzył maski: {0}")]
    Run(String),
    #[error("zły rozmiar obrazu")]
    Size,
}

/// Obraz RGB, wiersze od góry.
#[derive(Debug, Clone, Copy)]
pub struct Rgb<'a> {
    pub w: u32,
    pub h: u32,
    pub px: &'a [u8],
}

/// Przygotowanie pikseli, inne dla każdej rodziny modeli.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Family {
    side: usize,
    mean: [f32; 3],
    std: [f32; 3],
}

/// U²-Net: średnia i odchylenie zbioru ImageNet, bok 320 px.
const U2NET: Family = Family {
    side: 320,
    mean: [0.485, 0.456, 0.406],
    std: [0.229, 0.224, 0.225],
};
/// IS-Net: tylko przesunięcie o 0,5, bok 1024 px.
const ISNET: Family = Family {
    side: 1024,
    mean: [0.5; 3],
    std: [1.0; 3],
};

type Plan = TypedRunnableModel<TypedModel>;

/// Wczytany model, gotowy do użycia.
pub struct Model {
    plan: Plan,
    family: Family,
}

fn chain(e: TractError) -> String {
    e.chain()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(": ")
}

impl Model {
    /// Model dołączony do programu, wczytywany raz.
    pub fn builtin() -> Result<Arc<Model>, SegmentError> {
        static M: OnceLock<Mutex<Option<Arc<Model>>>> = OnceLock::new();
        let mut m = M
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(m) = &*m {
            return Ok(m.clone());
        }
        let new = Arc::new(Model::load(U2NETP)?);
        *m = Some(new.clone());
        Ok(new)
    }

    /// Wczytuje plik ONNX modelu U²-Net albo IS-Net.
    pub fn load(bytes: &[u8]) -> Result<Model, SegmentError> {
        Self::try_load(bytes).map_err(|e| SegmentError::Model(chain(e)))
    }

    fn try_load(mut bytes: &[u8]) -> TractResult<Model> {
        let mut onnx = tract_onnx::onnx();
        onnx.op_register.insert("Resize", resize::build);
        let proto = onnx.proto_model_for_read(&mut bytes)?;
        let family = family(&proto);
        let parsed: InferenceModel = onnx.model_for_proto_model(&proto)?;
        let n = family.side;
        let input: InferenceFact = f32::fact([1, 3, n, n]).into();
        let mut m = parsed.with_input_fact(0, input)?;
        // pierwsze wyjście to maska końcowa, pozostałe służą tylko do uczenia
        let first = m.output_outlets()?[0];
        m.set_output_outlets(&[first])?;
        let plan = m.into_optimized()?.into_runnable()?;
        Ok(Model { plan, family })
    }

    /// Prawdopodobieństwo pierwszego planu 0–255 w rozmiarze obrazu.
    pub fn mask(&self, im: Rgb) -> Result<Vec<u8>, SegmentError> {
        let (w, h) = (im.w as usize, im.h as usize);
        if w == 0 || h == 0 || im.px.len() != w * h * 3 {
            return Err(SegmentError::Size);
        }
        let n = self.family.side;
        let small = shrink(im, n);
        let max = small.iter().copied().fold(1.0f32, f32::max);
        // U²-Net uczono na obrazach podzielonych przez najjaśniejszą próbkę
        let max = if self.family == U2NET { max } else { 255.0 };
        let f = self.family;
        let mut x = vec![0f32; 3 * n * n];
        for (i, p) in small.as_chunks::<3>().0.iter().enumerate() {
            for c in 0..3 {
                x[c * n * n + i] = (p[c] / max - f.mean[c]) / f.std[c];
            }
        }
        let run = || -> TractResult<Vec<f32>> {
            let t = Tensor::from_shape(&[1, 3, n, n], &x)?;
            let r = self.plan.run(tvec!(t.into_tvalue()))?;
            Ok(r[0].as_slice::<f32>()?.to_vec())
        };
        let m = run().map_err(|e| SegmentError::Run(chain(e)))?;
        if m.len() != n * n || m.iter().any(|v| !v.is_finite()) {
            return Err(SegmentError::Run("nieoczekiwany wynik".into()));
        }
        // rozciągnięcie do pełnego zakresu; pusty wynik zostaje pusty
        let lo = m.iter().copied().fold(f32::MAX, f32::min);
        let hi = m.iter().copied().fold(f32::MIN, f32::max);
        let k = if hi > 0.1 && hi - lo > 1e-3 {
            255.0 / (hi - lo)
        } else {
            return Ok(vec![0; w * h]);
        };
        Ok(enlarge(&m, n, w, h, |v| {
            ((v - lo) * k).round().clamp(0.0, 255.0) as u8
        }))
    }
}

/// Rodzina po boku wejścia: IS-Net ma 1024 px, U²-Net 320 px.
fn family(p: &tract_onnx::pb::ModelProto) -> Family {
    use tract_onnx::pb::tensor_shape_proto::dimension::Value;
    use tract_onnx::pb::type_proto::Value as Ty;
    let side = p
        .graph
        .as_ref()
        .and_then(|g| g.input.first())
        .and_then(|i| i.r#type.as_ref())
        .and_then(|t| t.value.as_ref())
        .and_then(|t| match t {
            Ty::TensorType(t) => t.shape.as_ref(),
        })
        .and_then(|s| s.dim.last())
        .and_then(|d| match d.value {
            Some(Value::DimValue(n)) => Some(n),
            _ => None,
        });
    if side == Some(1024) {
        ISNET
    } else {
        U2NET
    }
}

/// Średnia obszarowa do `n × n` (przy małych obrazach najbliższe piksele).
fn shrink(im: Rgb, n: usize) -> Vec<f32> {
    let (w, h) = (im.w as usize, im.h as usize);
    let span = |i: usize, len: usize| {
        let a = i * len / n;
        (a, ((i + 1) * len / n).max(a + 1).min(len))
    };
    let mut out = Vec::with_capacity(n * n * 3);
    for y in 0..n {
        let (y0, y1) = span(y, h);
        for x in 0..n {
            let (x0, x1) = span(x, w);
            let mut s = [0u64; 3];
            for v in y0..y1 {
                for p in im.px[(v * w + x0) * 3..(v * w + x1) * 3].as_chunks::<3>().0 {
                    for c in 0..3 {
                        s[c] += u64::from(p[c]);
                    }
                }
            }
            let k = ((y1 - y0) * (x1 - x0)) as f32;
            out.extend(s.map(|v| v as f32 / k));
        }
    }
    out
}

/// Powiększenie dwuliniowe z `n × n` do `w × h`.
fn enlarge(m: &[f32], n: usize, w: usize, h: usize, f: impl Fn(f32) -> u8) -> Vec<u8> {
    let axis = |to: usize| -> Vec<(usize, usize, f32)> {
        (0..to)
            .map(|i| {
                let x = ((i as f32 + 0.5) * n as f32 / to as f32 - 0.5).clamp(0.0, (n - 1) as f32);
                let a = x as usize;
                (a, (a + 1).min(n - 1), x - a as f32)
            })
            .collect()
    };
    let (xs, ys) = (axis(w), axis(h));
    let mut out = Vec::with_capacity(w * h);
    for (y0, y1, fy) in ys {
        let (a, b) = (&m[y0 * n..][..n], &m[y1 * n..][..n]);
        for &(x0, x1, fx) in &xs {
            let p = a[x0] + (a[x1] - a[x0]) * fx;
            let q = b[x0] + (b[x1] - b[x0]) * fx;
            out.push(f(p + (q - p) * fy));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jasne tło i ciemny przedmiot z cieniowaniem.
    fn scene(w: u32, h: u32) -> Vec<u8> {
        let (cx, cy, r) = (w as f32 * 0.5, h as f32 * 0.5, h as f32 * 0.28);
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / r;
                px.extend(if d < 1.0 {
                    let s = (1.0 - d * d).sqrt();
                    [(60.0 + 150.0 * s) as u8, (30.0 + 60.0 * s) as u8, 30]
                } else {
                    let g = 225 + (y * 20 / h) as u8;
                    [g, g, g]
                });
            }
        }
        px
    }

    #[test]
    fn req_06_031_builtin_model_separates_object() {
        let (w, h) = (480, 300);
        let px = scene(w, h);
        let t = std::time::Instant::now();
        let m = Model::builtin().unwrap();
        let load = t.elapsed();
        let mask = m.mask(Rgb { w, h, px: &px }).unwrap();
        eprintln!("wczytanie {load:?}, razem {:?}", t.elapsed());
        assert_eq!(mask.len(), (w * h) as usize);
        let (mut inside, mut outside, mut wrong) = (0u32, 0u32, 0u32);
        for y in 0..h {
            for x in 0..w {
                let d = (x as f32 - 240.0).hypot(y as f32 - 150.0) / 84.0;
                let on = mask[(y * w + x) as usize] >= 128;
                if d < 0.9 {
                    inside += 1;
                    wrong += u32::from(!on);
                } else if d > 1.1 {
                    outside += 1;
                    wrong += u32::from(on);
                }
            }
        }
        assert!(
            f64::from(wrong) / f64::from(inside + outside) < 0.02,
            "{wrong} złych pikseli z {}",
            inside + outside
        );
    }

    #[test]
    fn req_06_031_bad_model_is_an_error() {
        assert!(matches!(
            Model::load(b"to nie jest model"),
            Err(SegmentError::Model(_))
        ));
        let m = Model::builtin().unwrap();
        assert_eq!(
            m.mask(Rgb {
                w: 2,
                h: 2,
                px: &[0; 3]
            }),
            Err(SegmentError::Size)
        );
    }
}
