//! Korekcja Reeda-Solomona nad ciałami GF(2^m).

pub struct Field {
    exp: Vec<u16>,
    log: Vec<u16>,
}

impl Field {
    /// Ciało o `size` elementach z wielomianem `poly`.
    pub fn new(size: usize, poly: usize) -> Self {
        let order = size - 1;
        let mut exp = vec![0u16; 2 * size];
        let mut log = vec![0u16; size];
        let mut x = 1usize;
        for (i, e) in exp.iter_mut().enumerate().take(order) {
            *e = x as u16;
            log[x] = i as u16;
            x <<= 1;
            if x >= size {
                x ^= poly;
            }
        }
        for i in order..2 * size {
            exp[i] = exp[i - order];
        }
        Field { exp, log }
    }

    fn mul(&self, a: u16, b: u16) -> u16 {
        if a == 0 || b == 0 {
            0
        } else {
            let k = self.log[usize::from(a)] + self.log[usize::from(b)];
            self.exp[usize::from(k)]
        }
    }

    /// `n` słów korekcji; pierwiastki wielomianu od α^`first`.
    pub fn remainder(&self, data: &[u16], n: usize, first: usize) -> Vec<u16> {
        // współczynniki od najwyższej potęgi, bez wiodącej jedynki
        let mut g = vec![0u16; n];
        if n == 0 {
            return g;
        }
        g[n - 1] = 1;
        for i in 0..n {
            let root = self.exp[(i + first) % (self.log.len() - 1)];
            for j in 0..n {
                g[j] = self.mul(g[j], root) ^ g.get(j + 1).copied().unwrap_or(0);
            }
        }
        let mut r = vec![0u16; n];
        for d in data {
            let f = d ^ r[0];
            r.rotate_left(1);
            r[n - 1] = 0;
            for (a, b) in r.iter_mut().zip(&g) {
                *a ^= self.mul(*b, f);
            }
        }
        r
    }
}
