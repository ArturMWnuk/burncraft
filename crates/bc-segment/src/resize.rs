//! Skalowanie dwuliniowe z ONNX (`Resize`, opset 11 i nowsze) dla sieci segmentacji.
//!
//! Zastępuje wersję z tract 0.22, która myli wejścia, gdy `roi` jest puste, i ekstrapoluje
//! na brzegach. Obsługuje to, czego używają U²-Net i IS-Net: tryb `linear`
//! ze współrzędnymi `half_pixel`, `pytorch_half_pixel` albo `align_corners`.

use tract_onnx::pb::NodeProto;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::internal::*;

#[derive(Debug, Clone, Hash)]
struct Bilinear {
    align_corners: bool,
    /// Czy ostatnie wejście to rozmiar wyniku (inaczej: skala).
    sizes: bool,
}

/// Buduje operację z węzła ONNX. Pierwsze wejście to dane, ostatnie rozmiar albo skala.
pub(crate) fn build(
    _: &tract_onnx::model::ParsingContext,
    node: &NodeProto,
) -> TractResult<(Box<dyn InferenceOp>, Vec<String>)> {
    let text = |name: &str| {
        node.attribute
            .iter()
            .find(|a| a.name == name)
            .map(|a| String::from_utf8_lossy(&a.s).into_owned())
    };
    let mode = text("mode").unwrap_or_else(|| "nearest".into());
    if mode != "linear" {
        bail!("Resize: tryb {mode}");
    }
    let align_corners = match text("coordinate_transformation_mode").as_deref() {
        None | Some("half_pixel" | "pytorch_half_pixel") => false,
        Some("align_corners") => true,
        Some(m) => bail!("Resize: współrzędne {m}"),
    };
    let sizes = node.input.get(3).is_some_and(|i| !i.is_empty());
    Ok((
        Box::new(Bilinear {
            align_corners,
            sizes,
        }),
        vec![],
    ))
}

impl Bilinear {
    fn output(&self, input: &[usize], last: &Tensor) -> TractResult<TVec<usize>> {
        let out: TVec<usize> = if self.sizes {
            let t = last.cast_to::<i64>()?;
            t.as_slice::<i64>()?.iter().map(|v| *v as usize).collect()
        } else {
            let t = last.cast_to::<f32>()?;
            t.as_slice::<f32>()?
                .iter()
                .zip(input)
                .map(|(s, n)| (*n as f32 * s) as usize)
                .collect()
        };
        if out.len() != 4 || input.len() != 4 || out[..2] != input[..2] {
            bail!("Resize: {input:?} → {out:?}");
        }
        if out[2..].iter().any(|n| *n == 0 || *n > 4096) {
            bail!("Resize: zły rozmiar {out:?}");
        }
        Ok(out)
    }

    /// Dla każdego punktu wyniku: dwa sąsiednie punkty wejścia i waga drugiego.
    fn axis(&self, from: usize, to: usize) -> Vec<(usize, usize, f32)> {
        (0..to)
            .map(|i| {
                let x = if self.align_corners {
                    if to > 1 {
                        i as f32 * (from - 1) as f32 / (to - 1) as f32
                    } else {
                        0.0
                    }
                } else {
                    (i as f32 + 0.5) * from as f32 / to as f32 - 0.5
                };
                let x = x.clamp(0.0, (from - 1) as f32);
                let a = x as usize;
                (a, (a + 1).min(from - 1), x - a as f32)
            })
            .collect()
    }
}

impl Op for Bilinear {
    fn name(&self) -> StaticName {
        "Bilinear".into()
    }

    op_as_typed_op!();
}

impl EvalOp for Bilinear {
    fn is_stateless(&self) -> bool {
        true
    }

    fn eval(&self, inputs: TVec<TValue>) -> TractResult<TVec<TValue>> {
        let (Some(x), Some(last)) = (inputs.first(), inputs.last()) else {
            bail!("Resize: brak wejść");
        };
        let shape = self.output(x.shape(), last)?;
        let (h, w) = (x.shape()[2], x.shape()[3]);
        let src = x.as_slice::<f32>()?;
        let (ys, xs) = (self.axis(h, shape[2]), self.axis(w, shape[3]));
        let mut out = Vec::with_capacity(shape.iter().product());
        for plane in src.chunks_exact(h * w) {
            for &(y0, y1, fy) in &ys {
                let (top, bottom) = (&plane[y0 * w..][..w], &plane[y1 * w..][..w]);
                for &(x0, x1, fx) in &xs {
                    let a = top[x0] + (top[x1] - top[x0]) * fx;
                    let b = bottom[x0] + (bottom[x1] - bottom[x0]) * fx;
                    out.push(a + (b - a) * fy);
                }
            }
        }
        Ok(tvec!(Tensor::from_shape(&shape, &out)?.into_tvalue()))
    }
}

impl InferenceRulesOp for Bilinear {
    fn rules<'r, 'p: 'r, 's: 'r>(
        &'s self,
        s: &mut Solver<'r>,
        inputs: &'p [TensorProxy],
        outputs: &'p [TensorProxy],
    ) -> InferenceResult {
        check_output_arity(outputs, 1)?;
        let last = inputs.len() - 1;
        s.equals(&inputs[0].datum_type, &outputs[0].datum_type)?;
        s.equals(&inputs[0].rank, 4)?;
        s.equals(&outputs[0].rank, 4)?;
        s.given_2(
            &inputs[0].shape,
            &inputs[last].value,
            move |s, shape, last| {
                let input: Option<TVec<usize>> = shape.iter().map(|d| d.to_usize().ok()).collect();
                let Some(input) = input else {
                    bail!("Resize: nieznany rozmiar wejścia");
                };
                for (i, n) in self.output(&input, &last)?.iter().enumerate() {
                    s.equals(&outputs[0].shape[i], n.to_dim())?;
                }
                Ok(())
            },
        )
    }

    as_op!();
    to_typed!();
}

impl TypedOp for Bilinear {
    as_op!();

    fn output_facts(&self, inputs: &[&TypedFact]) -> TractResult<TVec<TypedFact>> {
        let (Some(x), Some(last)) = (inputs.first(), inputs.last()) else {
            bail!("Resize: brak wejść");
        };
        let input: TVec<usize> = x
            .shape
            .iter()
            .map(|d| d.to_usize())
            .collect::<TractResult<_>>()?;
        let Some(k) = &last.konst else {
            bail!("Resize: zmienny rozmiar wyniku");
        };
        Ok(tvec!(x.datum_type.fact(&self.output(&input, k)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_repeat_the_border_pixel() {
        let op = Bilinear {
            align_corners: false,
            sizes: true,
        };
        let x = Tensor::from_shape(&[1, 1, 1, 2], &[0f32, 4.0]).unwrap();
        let n = Tensor::from_shape(&[4], &[1i64, 1, 1, 4]).unwrap();
        let r = op.eval(tvec!(x.into_tvalue(), n.into_tvalue())).unwrap();
        assert_eq!(r[0].as_slice::<f32>().unwrap(), [0.0, 1.0, 3.0, 4.0]);
    }
}
