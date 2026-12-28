//! Zdekodowany obraz w skali szarości z piramidą pomniejszeń (ADR 0017 §7).

/// Fragment obrazu 8-bit: wiersze od góry.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

#[derive(Debug)]
pub(crate) enum Samples {
    U8(Vec<u8>),
    U16(Vec<u16>),
}

#[derive(Debug)]
pub(crate) struct Level {
    pub w: u32,
    pub h: u32,
    pub px: Samples,
}

impl Level {
    /// Jasność 0–65535 (65535 = biały).
    #[inline]
    pub fn at(&self, x: u32, y: u32) -> u16 {
        let i = y as usize * self.w as usize + x as usize;
        match &self.px {
            Samples::U8(v) => u16::from(v[i]) * 257,
            Samples::U16(v) => v[i],
        }
    }

    fn half(&self) -> Level {
        let (w, h) = (self.w.div_ceil(2), self.h.div_ceil(2));
        // średnia 2 × 2; na nieparzystym brzegu piksel się powtarza
        fn run<T: Copy + Into<u32>>(s: &[T], sw: u32, sh: u32, f: impl Fn(u32) -> T) -> Vec<T> {
            let mut out = Vec::with_capacity(sw.div_ceil(2) as usize * sh.div_ceil(2) as usize);
            let row = |y: u32| &s[y as usize * sw as usize..(y as usize + 1) * sw as usize];
            for y in 0..sh.div_ceil(2) {
                let (a, b) = (row(2 * y), row((2 * y + 1).min(sh - 1)));
                for (p, q) in a.chunks(2).zip(b.chunks(2)) {
                    let (p1, q1) = (p[p.len() - 1], q[q.len() - 1]);
                    out.push(f(
                        (p[0].into() + p1.into() + q[0].into() + q1.into() + 2) / 4
                    ));
                }
            }
            out
        }
        let px = match &self.px {
            Samples::U8(v) => Samples::U8(run(v, self.w, self.h, |x| x as u8)),
            Samples::U16(v) => Samples::U16(run(v, self.w, self.h, |x| x as u16)),
        };
        Level { w, h, px }
    }
}

/// Obraz w skali szarości; przezroczystość złożona z białym tłem.
#[derive(Debug)]
pub struct Decoded {
    pub width: u32,
    pub height: u32,
    /// Głębia oryginału: 8 albo 16 bitów na kanał.
    pub bits: u8,
    pub(crate) levels: Vec<Level>,
}

impl Decoded {
    pub(crate) fn new(width: u32, height: u32, px: Samples) -> Decoded {
        let bits = if matches!(px, Samples::U8(_)) { 8 } else { 16 };
        let mut levels = vec![Level {
            w: width,
            h: height,
            px,
        }];
        while levels.last().is_some_and(|l| l.w > 1 || l.h > 1) {
            let next = levels[levels.len() - 1].half();
            levels.push(next);
        }
        Decoded {
            width,
            height,
            bits,
            levels,
        }
    }

    /// Jasność piksela 0–65535.
    pub fn at(&self, x: u32, y: u32) -> u16 {
        self.levels[0].at(x, y)
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// Rozmiar poziomu piramidy; każdy ma połowę boku poprzedniego.
    pub fn level_size(&self, level: usize) -> (u32, u32) {
        self.levels.get(level).map_or((0, 0), |l| (l.w, l.h))
    }

    /// Fragment poziomu piramidy (obcięty do obrazu; poza obrazem pusty).
    pub fn level_tile(&self, level: usize, x: u32, y: u32, w: u32, h: u32) -> Tile {
        let (lw, lh) = self.level_size(level);
        let (w, h) = (w.min(lw.saturating_sub(x)), h.min(lh.saturating_sub(y)));
        if w == 0 || h == 0 {
            return Tile {
                w: 0,
                h: 0,
                px: Vec::new(),
            };
        }
        let l = &self.levels[level];
        let mut px = Vec::with_capacity(w as usize * h as usize);
        for r in y..y + h {
            let i = r as usize * lw as usize + x as usize;
            match &l.px {
                Samples::U8(v) => px.extend_from_slice(&v[i..i + w as usize]),
                Samples::U16(v) => px.extend(v[i..i + w as usize].iter().map(|s| (s >> 8) as u8)),
            }
        }
        Tile { w, h, px }
    }

    /// Pamięć zajęta przez piksele.
    pub fn bytes(&self) -> usize {
        self.levels
            .iter()
            .map(|l| match &l.px {
                Samples::U8(v) => v.len(),
                Samples::U16(v) => v.len() * 2,
            })
            .sum()
    }
}
