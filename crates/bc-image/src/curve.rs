//! Krzywa przez punkty: monotoniczna interpolacja sześcienna (Fritsch i Carlson 1980).
//! Nie wychodzi poza punkty, a przed pierwszym i za ostatnim jest pozioma.

#[derive(Debug)]
pub(crate) struct Curve {
    p: Vec<[f64; 2]>,
    /// Nachylenia w punktach.
    m: Vec<f64>,
}

impl Curve {
    /// `None` dla krzywej bez punktów (brak zmian). Punkty sprawdza `validate`.
    pub fn new(p: &[[f64; 2]]) -> Option<Curve> {
        if p.len() < 2 {
            return None;
        }
        let d: Vec<f64> = p
            .windows(2)
            .map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0]))
            .collect();
        let mut m = vec![d[0]];
        for w in d.windows(2) {
            m.push(if w[0] * w[1] <= 0.0 {
                0.0
            } else {
                (w[0] + w[1]) / 2.0
            });
        }
        m.push(d[d.len() - 1]);
        for (i, &s) in d.iter().enumerate() {
            if s == 0.0 {
                (m[i], m[i + 1]) = (0.0, 0.0);
                continue;
            }
            let (a, b) = (m[i] / s, m[i + 1] / s);
            let r = a.hypot(b);
            if r > 3.0 {
                (m[i], m[i + 1]) = (3.0 * a / r * s, 3.0 * b / r * s);
            }
        }
        Some(Curve { p: p.to_vec(), m })
    }

    pub fn at(&self, x: f64) -> f64 {
        let (p, m) = (&self.p, &self.m);
        let last = p.len() - 1;
        if x <= p[0][0] {
            return p[0][1];
        }
        if x >= p[last][0] {
            return p[last][1];
        }
        let i = p.partition_point(|q| q[0] <= x) - 1;
        let h = p[i + 1][0] - p[i][0];
        let t = (x - p[i][0]) / h;
        let (t2, t3) = (t * t, t * t * t);
        (2.0 * t3 - 3.0 * t2 + 1.0) * p[i][1]
            + (t3 - 2.0 * t2 + t) * h * m[i]
            + (3.0 * t2 - 2.0 * t3) * p[i + 1][1]
            + (t3 - t2) * h * m[i + 1]
    }
}
