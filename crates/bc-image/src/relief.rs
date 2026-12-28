//! Rysunek reliefu z mapy głębi (REQ-02-022).

use crate::Raster;

/// Relief oświetlony z lewej góry (szary 8-bit, wymiary siatki `r`) oraz głębokość
/// najgłębszego i najpłytszego miejsca w mm. `r` musi być w trybie 16-bitowym;
/// `relief` to głębokość czarnego w mm, a `exaggerate` przewyższenie rysunku.
pub fn shaded_relief(r: &Raster, relief: f64, exaggerate: f64) -> (Vec<u8>, [f64; 2]) {
    let (w, h) = (r.cols() as usize, r.rows() as usize);
    let mut z = vec![0u16; w * h];
    for (y, row) in z.chunks_exact_mut(w).enumerate() {
        r.row16(y as u32, row);
    }
    let (lo, hi) = z
        .iter()
        .fold((u16::MAX, 0), |(a, b), v| (a.min(*v), b.max(*v)));
    let depth = |v: u16| relief * (1.0 - f64::from(v) / 65535.0);
    let k = relief * exaggerate / 65535.0;
    let (px, py) = (r.grid().px, r.grid().py);
    let at = |x: usize, y: usize| f64::from(z[y * w + x]) * k;
    let light = [-0.5, 0.5, std::f64::consts::FRAC_1_SQRT_2];
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        let (up, down) = (y.saturating_sub(1), (y + 1).min(h - 1));
        for x in 0..w {
            let (a, b) = (x.saturating_sub(1), (x + 1).min(w - 1));
            // nachylenie w mm/mm; wiersz 0 jest na górze
            let dx = (at(b, y) - at(a, y)) / ((b - a).max(1) as f64 * px);
            let dy = (at(x, up) - at(x, down)) / ((down - up).max(1) as f64 * py);
            let n = (dx * dx + dy * dy + 1.0).sqrt();
            let s = (-dx * light[0] - dy * light[1] + light[2]) / n;
            out.push((40.0 + 215.0 * s.clamp(0.0, 1.0)).round() as u8);
        }
    }
    (out, [depth(lo), depth(hi)])
}
