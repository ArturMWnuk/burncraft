//! Sztuczna kamera do testów: rysuje płaszczyznę widzianą przez obiektyw o znanych
//! parametrach. Wzory są zapisane niezależnie od kodu biblioteki.
#![allow(dead_code)]

use bc_camera::frame::Frame;

pub type P2 = [f64; 2];

#[derive(Clone, Copy)]
pub struct Eye {
    pub size: [u32; 2],
    pub f: f64,
    pub c: P2,
    pub fisheye: bool,
    /// k1, k2 (zwykły obiektyw) albo współczynniki kąta (rybie oko).
    pub k: [f64; 2],
}

/// Położenie kamery: obroty wokół osi x, y, z (stopnie) i środek płaszczyzny w układzie kamery.
#[derive(Clone, Copy)]
pub struct Pose {
    pub rx: f64,
    pub ry: f64,
    pub rz: f64,
    pub t: [f64; 3],
}

impl Pose {
    pub fn axes(&self) -> [[f64; 3]; 3] {
        let (a, b, c) = (
            self.rx.to_radians(),
            self.ry.to_radians(),
            self.rz.to_radians(),
        );
        // kolumny macierzy Rx·Ry·Rz
        let turn = |v: [f64; 3]| {
            let v = [
                v[0] * c.cos() - v[1] * c.sin(),
                v[0] * c.sin() + v[1] * c.cos(),
                v[2],
            ];
            let v = [
                v[0] * b.cos() + v[2] * b.sin(),
                v[1],
                -v[0] * b.sin() + v[2] * b.cos(),
            ];
            [
                v[0],
                v[1] * a.cos() - v[2] * a.sin(),
                v[1] * a.sin() + v[2] * a.cos(),
            ]
        };
        [
            turn([1.0, 0.0, 0.0]),
            turn([0.0, 1.0, 0.0]),
            turn([0.0, 0.0, 1.0]),
        ]
    }
}

impl Eye {
    pub fn standard() -> Eye {
        Eye {
            size: [1280, 960],
            f: 950.0,
            c: [652.0, 471.0],
            fisheye: false,
            k: [-0.22, 0.06],
        }
    }

    pub fn fisheye() -> Eye {
        Eye {
            size: [1280, 960],
            f: 520.0,
            c: [631.0, 488.0],
            fisheye: true,
            k: [-0.03, 0.004],
        }
    }

    /// Kierunek → piksel.
    pub fn see(&self, x: f64, y: f64) -> P2 {
        let r = x.hypot(y);
        let s = if r < 1e-12 {
            1.0
        } else if self.fisheye {
            let t = r.atan();
            (t + self.k[0] * t.powi(3) + self.k[1] * t.powi(5)) / r
        } else {
            1.0 + self.k[0] * r.powi(2) + self.k[1] * r.powi(4)
        };
        [self.c[0] + self.f * x * s, self.c[1] + self.f * y * s]
    }

    /// Punkt płaszczyzny → piksel.
    pub fn plane(&self, pose: &Pose, p: P2) -> P2 {
        self.space(pose, [p[0], p[1], 0.0])
    }

    /// Punkt nad płaszczyzną (z w układzie płaszczyzny) → piksel.
    pub fn space(&self, pose: &Pose, p: [f64; 3]) -> P2 {
        let a = pose.axes();
        let q: [f64; 3] =
            std::array::from_fn(|i| a[0][i] * p[0] + a[1][i] * p[1] + a[2][i] * p[2] + pose.t[i]);
        self.see(q[0] / q[2], q[1] / q[2])
    }

    /// Odległość od środka obrazu (co 1/8 piksela) → promień w układzie znormalizowanym,
    /// odczytany z gęstej tablicy funkcji `see`.
    fn radii(&self) -> Vec<f64> {
        let max = if self.fisheye { 6.0 } else { 1.1 };
        const N: usize = 60_000;
        let mut out = Vec::new();
        let (mut r0, mut l0) = (0.0, 0.0);
        for i in 1..=N {
            let r = max * i as f64 / N as f64;
            let l = self.see(r, 0.0)[0] - self.c[0];
            while (out.len() as f64) / 8.0 <= l {
                let want = out.len() as f64 / 8.0;
                out.push(r0 + (r - r0) * (want - l0) / (l - l0));
            }
            (r0, l0) = (r, l);
        }
        out
    }
    /// Zdjęcie płaszczyzny; `color` podaje jasność punktu (mm), poza nią jest szaro.
    pub fn shoot(&self, pose: &Pose, color: impl Fn(P2) -> [f64; 3]) -> Frame {
        let a = pose.axes();
        let [w, h] = self.size;
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        const N: usize = 3;
        let mut noise = 7u32;
        let radii = self.radii();
        let ray = |p: P2| {
            let d = [p[0] - self.c[0], p[1] - self.c[1]];
            let l = d[0].hypot(d[1]).max(1e-9);
            let i = l * 8.0;
            let (a, b) = (radii.get(i as usize)?, radii.get(i as usize + 1)?);
            let r = a + (b - a) * i.fract();
            Some([d[0] / l * r, d[1] / l * r])
        };
        for y in 0..h {
            for x in 0..w {
                let mut s = [0.0; 3];
                for k in 0..N * N {
                    let p = [
                        f64::from(x) + ((k % N) as f64 + 0.5) / N as f64,
                        f64::from(y) + ((k / N) as f64 + 0.5) / N as f64,
                    ];
                    let v = ray(p).and_then(|r| hit(&a, pose.t, r));
                    let c = v.map_or([90.0; 3], &color);
                    for i in 0..3 {
                        s[i] += c[i] / (N * N) as f64;
                    }
                }
                // szum ±3 poziomy, jak w prawdziwej kamerze
                noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
                let e = f64::from(noise >> 24) / 255.0 * 6.0 - 3.0;
                rgb.extend(s.map(|v| (v + e).round().clamp(0.0, 255.0) as u8));
            }
        }
        Frame { w, h, rgb }
    }
}

/// Przecięcie promienia z płaszczyzną.
fn hit(a: &[[f64; 3]; 3], t: [f64; 3], r: P2) -> Option<P2> {
    let n = a[2];
    let v = [r[0], r[1], 1.0];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let d = dot(n, v);
    if d.abs() < 1e-6 {
        return None;
    }
    let s = dot(n, t) / d;
    if s <= 0.0 {
        return None;
    }
    let q = [v[0] * s - t[0], v[1] * s - t[1], v[2] * s - t[2]];
    Some([dot(a[0], q), dot(a[1], q)])
}

const INK: [f64; 3] = [45.0, 40.0, 38.0];
const PAPER: [f64; 3] = [205.0, 196.0, 180.0];

/// Szachownica cols × rows pól o boku `step`, środek w zerze, margines z papieru.
pub fn chessboard(cols: i32, rows: i32, step: f64) -> impl Fn(P2) -> [f64; 3] {
    move |p| {
        let x = p[0] / step + f64::from(cols) / 2.0;
        let y = p[1] / step + f64::from(rows) / 2.0;
        let (i, j) = (x.floor() as i32, y.floor() as i32);
        let on = (0..cols).contains(&i) && (0..rows).contains(&j) && (i + j) % 2 == 0;
        if on {
            INK
        } else {
            PAPER
        }
    }
}

pub fn dots(cols: i32, rows: i32, step: f64) -> impl Fn(P2) -> [f64; 3] {
    move |p| {
        let x = p[0] / step + f64::from(cols - 1) / 2.0;
        let y = p[1] / step + f64::from(rows - 1) / 2.0;
        let (i, j) = (x.round(), y.round());
        let on = (0..cols).contains(&(i as i32)) && (0..rows).contains(&(j as i32));
        if on && (x - i).hypot(y - j) < 0.25 {
            INK
        } else {
            PAPER
        }
    }
}

/// Znacznik: rodzina, numer, lewy górny róg (y w dół) i bok w mm.
pub struct Mark {
    pub family: &'static str,
    pub id: usize,
    pub at: P2,
    pub side: f64,
}

pub fn marks(list: Vec<Mark>, negative: bool) -> impl Fn(P2) -> [f64; 3] {
    let m: Vec<_> = list
        .into_iter()
        .map(|m| {
            let c = bc_codes::markers::encode(m.family, &m.id.to_string()).unwrap();
            (m, c)
        })
        .collect();
    move |p| {
        let dark = m.iter().any(|(m, c)| {
            let n = c.width as f64;
            let x = (p[0] - m.at[0]) / m.side * n;
            let y = (p[1] - m.at[1]) / m.side * n;
            x >= 0.0 && y >= 0.0 && x < n && y < n && c.get(x as usize, y as usize)
        });
        if dark != negative {
            INK
        } else {
            PAPER
        }
    }
}

/// Dziewięć ujęć wzorca pod różnymi kątami; `z` = odległość środka.
pub fn poses(z: f64, spread: f64) -> Vec<Pose> {
    [
        (0.0, 0.0, 0.0, 0.0, 0.0, 1.0),
        (25.0, 5.0, 3.0, -0.8, 0.0, 1.1),
        (-25.0, 0.0, -4.0, 0.8, 0.1, 1.1),
        (3.0, 28.0, 8.0, 0.0, -0.7, 1.15),
        (0.0, -28.0, -8.0, 0.1, 0.7, 1.15),
        (18.0, 18.0, 95.0, -0.6, -0.5, 1.2),
        (-18.0, 18.0, 10.0, 0.7, -0.5, 1.2),
        (18.0, -18.0, -12.0, -0.7, 0.5, 1.2),
        (-15.0, -20.0, 5.0, 0.7, 0.5, 1.2),
    ]
    .iter()
    .map(|&(rx, ry, rz, x, y, k)| Pose {
        rx,
        ry,
        rz,
        t: [x * spread, y * spread * 0.75, z * k],
    })
    .collect()
}
