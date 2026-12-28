//! Rozpraszanie błędu (ADR 0017 §5, §6): cały obraz liczony raz, po jednym bicie na
//! piksel, równolegle wierszami.
//!
//! Wiersz potrzebuje błędów z dwóch wierszy powyżej tylko do dwóch pikseli w prawo.
//! Wątek może więc liczyć następny wiersz, gdy poprzedni wyprzedza go o blok. Wynik
//! jest identyczny z liczeniem po kolei.

use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

use bc_doc::ImageMode;

/// Wagi błędu z publikacji: `prev` = wiersz bieżący (x−1, x−2), `up1`/`up2` = wiersze
/// powyżej dla x−2…x+2, `den` = dzielnik.
struct Kernel {
    prev: [i32; 2],
    up1: [i32; 5],
    up2: [i32; 5],
    den: i32,
}

fn kernel(m: ImageMode) -> Option<Kernel> {
    let k = |prev, up1, up2, den| {
        Some(Kernel {
            prev,
            up1,
            up2,
            den,
        })
    };
    const Z: [i32; 5] = [0; 5];
    match m {
        ImageMode::Dither | ImageMode::Sketch => k([7, 0], [0, 1, 5, 3, 0], Z, 16),
        ImageMode::Atkinson => k([1, 1], [0, 1, 1, 1, 0], [0, 0, 1, 0, 0], 8),
        ImageMode::Stucki => k([8, 4], [2, 4, 8, 4, 2], [1, 2, 4, 2, 1], 42),
        ImageMode::Jarvis => k([7, 5], [3, 5, 7, 5, 3], [1, 3, 5, 3, 1], 48),
        ImageMode::Sierra => k([5, 3], [2, 4, 5, 4, 2], [0, 2, 3, 2, 0], 32),
        ImageMode::Burkes => k([8, 4], [2, 4, 8, 4, 2], Z, 32),
        _ => None,
    }
}

/// Czy tryb zależy od wcześniejszych pikseli.
pub(crate) fn is_diffusion(m: ImageMode) -> bool {
    kernel(m).is_some()
}

/// Wynik ditheru: bit 1 = wiązka.
#[derive(Debug)]
pub(crate) struct Bits {
    words: usize,
    data: Vec<u64>,
}

impl Bits {
    #[inline]
    pub fn on(&self, x: u32, y: u32) -> bool {
        let w = self.data[y as usize * self.words + x as usize / 64];
        w >> (x % 64) & 1 == 1
    }

    pub fn bytes(&self) -> usize {
        self.data.len() * 8
    }
}

/// Cieniowanie długością impulsu (ADR 0018 §2): wiersz dzielony na komórki po `cell`
/// punktów, w każdej najwyżej jeden impuls nie krótszy niż `min`. Zaczernienie, które się
/// nie zmieściło, przechodzi na następną komórkę.
pub(crate) fn pulses(
    w: u32,
    h: u32,
    cell: usize,
    min: usize,
    tone: &(dyn Fn(u32, &mut [i32]) + Sync),
) -> Bits {
    let words = (w as usize).div_ceil(64);
    let mut data = vec![0u64; words * h as usize];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let part = (h as usize).div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (t, rows) in data.chunks_mut(part * words).enumerate() {
            s.spawn(move || {
                let mut row = vec![0i32; w as usize];
                for (i, out) in rows.chunks_mut(words).enumerate() {
                    let y = t * part + i;
                    tone(y as u32, &mut row);
                    // komórki i reszta przesunięte między wierszami, żeby impulsy nie
                    // układały się w pionowe pasy
                    let shift = if y % 2 == 1 { cell / 2 } else { 0 };
                    let mut carry = min as f64 * ((y as f64 * 0.618_034).fract() - 0.5);
                    let mut x0 = 0;
                    while x0 < row.len() {
                        if row[x0] < 0 {
                            x0 += 1;
                            continue;
                        }
                        let end = ((x0 + shift) / cell + 1) * cell - shift;
                        let n = row[x0..end.min(row.len())]
                            .iter()
                            .take_while(|&&v| v >= 0)
                            .count();
                        carry += row[x0..x0 + n]
                            .iter()
                            .map(|&v| 1.0 - f64::from(v) / 65535.0)
                            .sum::<f64>();
                        let len = (carry.round().max(0.0) as usize).min(n);
                        if len > 0 && len >= min {
                            carry -= len as f64;
                            let a = x0 + (n - len) / 2;
                            for x in a..a + len {
                                out[x / 64] |= 1 << (x % 64);
                            }
                        }
                        x0 += n;
                    }
                }
            });
        }
    });
    Bits { words, data }
}

const BLOCK: usize = 512;
/// Zapas po bokach bufora błędu: wagi sięgają dwóch pikseli.
const PAD: usize = 2;

/// Dithering `w × h`; `tone(y, wiersz)` wpisuje jasność 0–65535 albo −1 (poza obrazem).
pub(crate) fn dither(
    mode: ImageMode,
    w: u32,
    h: u32,
    tone: &(dyn Fn(u32, &mut [i32]) + Sync),
) -> Bits {
    let k = kernel(mode).expect("tryb z rozpraszaniem błędu");
    let (w, h) = (w as usize, h as usize);
    let words = w.div_ceil(64);
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let threads = cores.min(w / (2 * BLOCK) + 1).min(h).max(1);
    let ring = threads + 3;
    let errs: Vec<Vec<AtomicI32>> = (0..ring)
        .map(|_| (0..w + 2 * PAD).map(|_| AtomicI32::new(0)).collect())
        .collect();
    // ile pikseli wiersza jest gotowych; element 0 to pusty wiersz przed pierwszym
    let done: Vec<AtomicU32> = (0..h).map(|_| AtomicU32::new(0)).collect();
    let work = |t: usize| {
        let mut out: Vec<u64> = Vec::with_capacity(h.div_ceil(threads) * words);
        let mut row = vec![0i32; w];
        let mut acc = vec![0i32; BLOCK];
        let mut above = vec![0i32; BLOCK + 2 * PAD];
        for y in (t..h).step_by(threads) {
            tone(y as u32, &mut row);
            let base = out.len();
            out.resize(base + words, 0);
            let mine = &errs[y % ring];
            let (mut e1, mut e2) = (0i32, 0i32);
            let mut x0 = 0;
            while x0 < w {
                let x1 = (x0 + BLOCK).min(w);
                let n = x1 - x0;
                acc[..n].fill(0);
                if y > 0 {
                    wait(&done[y - 1], (x1 + PAD).min(w) as u32);
                    for (dy, ws) in [(1, &k.up1), (2, &k.up2)] {
                        if y < dy || ws.iter().all(|&v| v == 0) {
                            continue;
                        }
                        let src = &errs[(y - dy) % ring][x0..x1 + 2 * PAD];
                        for (a, s) in above.iter_mut().zip(src) {
                            *a = s.load(Ordering::Relaxed);
                        }
                        for (i, a) in acc[..n].iter_mut().enumerate() {
                            let s = &above[i..i + 5];
                            *a += s[0] * ws[0]
                                + s[1] * ws[1]
                                + s[2] * ws[2]
                                + s[3] * ws[3]
                                + s[4] * ws[4];
                        }
                    }
                }
                let slots = &mine[x0 + PAD..x1 + PAD];
                for (i, ((&v, &a), slot)) in
                    row[x0..x1].iter().zip(&acc[..n]).zip(slots).enumerate()
                {
                    let e = if v < 0 {
                        0
                    } else {
                        let s = v + (a + e1 * k.prev[0] + e2 * k.prev[1]) / k.den;
                        if s < 32768 {
                            out[base + (x0 + i) / 64] |= 1 << ((x0 + i) % 64);
                            s
                        } else {
                            s - 65535
                        }
                    };
                    slot.store(e, Ordering::Relaxed);
                    (e2, e1) = (e1, e);
                }
                done[y].store(x1 as u32, Ordering::Release);
                x0 = x1;
            }
        }
        out
    };
    let mut data = vec![0u64; words * h];
    let parts: Vec<Vec<u64>> = if threads == 1 {
        vec![work(0)]
    } else {
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..threads).map(|t| s.spawn(move || work(t))).collect();
            hs.into_iter()
                .map(|h| h.join().expect("wątek ditheru"))
                .collect()
        })
    };
    for (t, p) in parts.iter().enumerate() {
        for (i, r) in p.chunks_exact(words).enumerate() {
            let y = t + i * threads;
            data[y * words..(y + 1) * words].copy_from_slice(r);
        }
    }
    Bits { words, data }
}

/// Czeka, aż wiersz ma gotowe `need` pikseli.
fn wait(done: &AtomicU32, need: u32) {
    let mut spins = 0u32;
    while done.load(Ordering::Acquire) < need {
        spins += 1;
        if spins < 64 {
            std::hint::spin_loop();
        } else {
            std::thread::yield_now();
        }
    }
}
