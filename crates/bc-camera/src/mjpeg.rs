//! Wycinanie kolejnych plików JPEG ze strumienia bajtów.
//!
//! Ten sam rozbiór obsługuje kamery MJPEG (multipart: nagłówki części są pomijane) i wyjście
//! programu ffmpeg. Koniec obrazu wyznacza budowa pliku, a nie samo `FF D9`, bo takie bajty
//! mogą wystąpić w miniaturze zapisanej w nagłówku.

use crate::frame::MAX_BYTES;

#[derive(Debug, Clone, Copy, PartialEq)]
enum At {
    /// Szukanie początku obrazu.
    Outside,
    /// Nagłówek: następny znacznik zaczyna się w tym miejscu.
    Marker(usize),
    /// Dane obrazu, przeszukane do tego miejsca.
    Scan(usize),
}

#[derive(Debug)]
pub struct Splitter {
    buf: Vec<u8>,
    at: At,
}

impl Default for Splitter {
    fn default() -> Self {
        Splitter {
            buf: Vec::new(),
            at: At::Outside,
        }
    }
}

impl Splitter {
    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Następny pełny obraz; błąd, gdy obraz przekracza limit rozmiaru.
    pub fn next_image(&mut self) -> Result<Option<Vec<u8>>, String> {
        loop {
            match self.at {
                At::Outside => {
                    let Some(i) = self.buf.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) else {
                        let keep = self.buf.len().min(2);
                        self.buf.drain(..self.buf.len() - keep);
                        return Ok(None);
                    };
                    self.buf.drain(..i);
                    self.at = At::Marker(2);
                }
                At::Marker(i) => {
                    let b = &self.buf;
                    if b.len() < i + 2 {
                        return self.wait();
                    }
                    if b[i] != 0xFF {
                        self.restart();
                        continue;
                    }
                    match b[i + 1] {
                        // wypełnienie przed znacznikiem
                        0xFF => self.at = At::Marker(i + 1),
                        0xD9 => return Ok(Some(self.take(i + 2))),
                        0x01 | 0xD0..=0xD7 => self.at = At::Marker(i + 2),
                        0x00 | 0xD8 => self.restart(),
                        m => {
                            if b.len() < i + 4 {
                                return self.wait();
                            }
                            let len = usize::from(b[i + 2]) << 8 | usize::from(b[i + 3]);
                            if len < 2 {
                                self.restart();
                                continue;
                            }
                            let next = i + 2 + len;
                            self.at = if m == 0xDA {
                                At::Scan(next)
                            } else {
                                At::Marker(next)
                            };
                        }
                    }
                }
                At::Scan(from) => {
                    let mut i = from;
                    let mut end = None;
                    while i + 1 < self.buf.len() {
                        if self.buf[i] != 0xFF {
                            i += 1;
                            continue;
                        }
                        match self.buf[i + 1] {
                            0x00 | 0xD0..=0xD7 => i += 2,
                            0xFF => i += 1,
                            _ => {
                                end = Some(i);
                                break;
                            }
                        }
                    }
                    match end {
                        // koniec albo kolejny przebieg obrazu progresywnego
                        Some(i) => self.at = At::Marker(i),
                        None => {
                            self.at = At::Scan(i);
                            return self.wait();
                        }
                    }
                }
            }
        }
    }

    fn wait(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.buf.len() > MAX_BYTES {
            *self = Splitter::default();
            return Err("klatka większa niż 64 MB".into());
        }
        Ok(None)
    }

    /// To nie był obraz: szukaj dalej za jego początkiem.
    fn restart(&mut self) {
        self.buf.drain(..2);
        self.at = At::Outside;
    }

    fn take(&mut self, end: usize) -> Vec<u8> {
        self.at = At::Outside;
        let rest = self.buf.split_off(end);
        std::mem::replace(&mut self.buf, rest)
    }
}
