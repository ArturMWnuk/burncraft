//! Generator płytek testowych (REQ-07-094…103, ADR 0016 §5–6). Sama geometria
//! i ustawienia pól; do dokumentu wstawia je `bc-commands`.

use bc_doc::{CutOverride, LayerMode};
use bc_text::hershey::{layout, Font};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Największy wymiar płytki, mm (REQ-07-097).
pub const MAX_SIZE: f64 = 400.0;
pub const MIN_SIZE: f64 = 10.0;
const MAX_STEPS: u32 = 50;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TestKind {
    /// Siatka dwóch parametrów.
    #[default]
    Grid,
    /// Odstęp linii wypełnienia.
    Interval,
    /// Przesunięcie linii powrotnych.
    ScanOffset,
    /// Ostrość: wysokości Z albo pochylony materiał.
    Focus,
    /// Szerokość szczeliny.
    Kerf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Param {
    /// %
    PowerMax,
    /// mm/s
    Speed,
    Passes,
    /// mm
    Interval,
    /// Hz
    PwmHz,
    /// ns (Q-pulse)
    PulseNs,
    /// mm
    ZOffset,
    /// mm
    ScanOffset,
}

impl Param {
    fn title(self, lang: Lang) -> &'static str {
        use Param::*;
        match (lang, self) {
            (Lang::Pl, PowerMax) => "Moc [%]",
            (Lang::Pl, Speed) => "Prędkość [mm/s]",
            (Lang::Pl, Passes) => "Przejścia",
            (Lang::Pl, Interval) => "Odstęp linii [mm]",
            (Lang::Pl, PwmHz) => "Częstotliwość [Hz]",
            (Lang::Pl, PulseNs) => "Impuls [ns]",
            (Lang::Pl, ZOffset) => "Z [mm]",
            (Lang::Pl, ScanOffset) => "Scan offset [mm]",
            (Lang::En, PowerMax) => "Power [%]",
            (Lang::En, Speed) => "Speed [mm/s]",
            (Lang::En, Passes) => "Passes",
            (Lang::En, Interval) => "Interval [mm]",
            (Lang::En, PwmHz) => "Frequency [Hz]",
            (Lang::En, PulseNs) => "Pulse [ns]",
            (Lang::En, ZOffset) => "Z [mm]",
            (Lang::En, ScanOffset) => "Scan offset [mm]",
        }
    }

    fn whole(self) -> bool {
        matches!(self, Param::Passes | Param::PwmHz)
    }

    fn set(self, c: &mut CutOverride, v: f64) {
        match self {
            Param::PowerMax => c.power_max = Some(v),
            Param::Speed => c.speed = Some(v),
            Param::Passes => c.passes = Some(v as u32),
            Param::Interval => c.interval = Some(v),
            Param::PwmHz => c.pwm_hz = Some(v as u32),
            Param::PulseNs => c.pulse_ns = Some(v),
            Param::ZOffset => c.z_offset = Some(v),
            Param::ScanOffset => c.scan_offset = Some(v),
        }
    }

    /// Wartość parametru we własnych ustawieniach pola.
    pub fn get(self, c: &CutOverride) -> Option<f64> {
        match self {
            Param::PowerMax => c.power_max,
            Param::Speed => c.speed,
            Param::Passes => c.passes.map(f64::from),
            Param::Interval => c.interval,
            Param::PwmHz => c.pwm_hz.map(f64::from),
            Param::PulseNs => c.pulse_ns,
            Param::ZOffset => c.z_offset,
            Param::ScanOffset => c.scan_offset,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    #[default]
    Pl,
    En,
}

/// Oś testu: `steps` wartości od `from` do `to` w równych krokach.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Axis {
    pub param: Param,
    pub from: f64,
    pub to: f64,
    /// 1–50
    pub steps: u32,
}

impl Axis {
    pub fn values(&self) -> Result<Vec<f64>, String> {
        if self.steps == 0 || self.steps > MAX_STEPS {
            return Err(format!("steps: 1–{MAX_STEPS}"));
        }
        if !(self.from.is_finite() && self.to.is_finite()) {
            return Err("from, to: liczby skończone".into());
        }
        let n = f64::from(self.steps.max(2) - 1);
        let v: Vec<f64> = (0..self.steps)
            .map(|i| {
                let v = self.from + (self.to - self.from) * f64::from(i) / n;
                (v * 1000.0).round() / 1000.0
            })
            .collect();
        for x in &v {
            if self.param.whole() && (x.fract() != 0.0 || *x < 1.0 || *x > 1e9) {
                return Err(format!(
                    "{}: wartości muszą być całkowite i ≥ 1 (wyszło {x}) — zmień zakres albo liczbę kroków",
                    self.param.title(Lang::Pl)
                ));
            }
            let mut c = CutOverride::default();
            self.param.set(&mut c, *x);
            c.validate()?;
        }
        if v.windows(2).any(|w| w[0] == w[1]) {
            return Err("from i to muszą dawać różne wartości w każdym kroku".into());
        }
        Ok(v)
    }
}

/// Opis płytki.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub kind: TestKind,
    pub x: Option<Axis>,
    pub y: Option<Axis>,
    pub width: f64,
    pub height: f64,
    pub labels: bool,
    pub label_height: f64,
    pub title: Option<String>,
    pub lang: Lang,
    /// Ostrość na pochylonym materiale.
    pub tilt: bool,
    /// Liczba pasków testu kerfu.
    pub strips: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// Dane ścieżki SVG (mm, lewy dolny róg płytki w 0, 0).
    pub d: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub cut: CutOverride,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub d: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plate {
    pub cells: Vec<Cell>,
    pub labels: Vec<Label>,
    /// Tryb warstwy pól.
    pub fill: bool,
    /// Etykiety zmniejszone poniżej 1,5 mm — mogą być nieczytelne.
    pub small_labels: bool,
}

impl TestKind {
    /// Nazwa testu na liście i w nazwie grupy.
    pub fn title(self, lang: Lang) -> &'static str {
        use TestKind::*;
        match (lang, self) {
            (Lang::Pl, Grid) => "Test: siatka",
            (Lang::Pl, Interval) => "Test: odstęp linii",
            (Lang::Pl, ScanOffset) => "Test: scan offset",
            (Lang::Pl, Focus) => "Test: ostrość",
            (Lang::Pl, Kerf) => "Test: kerf",
            (Lang::En, Grid) => "Test: grid",
            (Lang::En, Interval) => "Test: interval",
            (Lang::En, ScanOffset) => "Test: scan offset",
            (Lang::En, Focus) => "Test: focus",
            (Lang::En, Kerf) => "Test: kerf",
        }
    }
}

impl Spec {
    /// Tryb warstwy pól, gdy użytkownik go nie poda.
    pub fn default_mode(&self) -> LayerMode {
        match self.kind {
            TestKind::Focus | TestKind::Kerf => LayerMode::Line,
            _ => LayerMode::Fill,
        }
    }

    /// Osie po uzupełnieniu brakujących wartości domyślnych.
    pub fn axes(&self) -> Result<(Option<Axis>, Option<Axis>), String> {
        let ax = |param, from, to, steps| Axis {
            param,
            from,
            to,
            steps,
        };
        let only = |a: Option<Axis>, d: Axis| -> Result<Axis, String> {
            let a = a.unwrap_or(d);
            if a.param != d.param {
                return Err(format!(
                    "x: ten test zmienia tylko „{}”",
                    d.param.title(Lang::Pl)
                ));
            }
            Ok(a)
        };
        let (x, y) = match self.kind {
            TestKind::Grid => (
                Some(self.x.unwrap_or(ax(Param::PowerMax, 10.0, 100.0, 10))),
                Some(self.y.unwrap_or(ax(Param::Speed, 50.0, 500.0, 10))),
            ),
            TestKind::Interval => (
                Some(only(self.x, ax(Param::Interval, 0.05, 0.3, 6))?),
                self.y,
            ),
            TestKind::ScanOffset => (
                Some(only(self.x, ax(Param::ScanOffset, -0.3, 0.3, 7))?),
                self.y,
            ),
            TestKind::Focus => {
                if self.y.is_some() {
                    return Err("y: test ostrości ma jedną oś".into());
                }
                let d = if self.tilt {
                    ax(Param::ZOffset, 0.0, 10.0, 11)
                } else {
                    ax(Param::ZOffset, -5.0, 5.0, 11)
                };
                (Some(only(self.x, d)?), None)
            }
            TestKind::Kerf => {
                if self.x.is_some() || self.y.is_some() {
                    return Err("x, y: test kerfu nie ma osi — podaj strips".into());
                }
                (None, None)
            }
        };
        if let (Some(a), Some(b)) = (x, y) {
            if a.param == b.param {
                return Err("x i y: dwa różne parametry".into());
            }
        }
        Ok((x, y))
    }
}

fn n(v: f64) -> f64 {
    (v * 1e4).round() / 1e4
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let (x0, y0, x1, y1) = (n(x0), n(y0), n(x1), n(y1));
    format!("M{x0} {y0} L{x1} {y0} L{x1} {y1} L{x0} {y1} Z")
}

fn line(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    format!("M{} {} L{} {}", n(x0), n(y0), n(x1), n(y1))
}

/// Napis wpisany w prostokąt `w` × `h` i wyrównany do jego środka.
struct Fit {
    text: String,
    height: f64,
    /// Obrys kresek względem linii bazowej.
    b: [f64; 4],
}

fn fit(text: &str, height: f64, max_w: f64) -> Option<Fit> {
    let t = layout(Font::Sans, text, height);
    let b = t.bounds()?;
    let k = (max_w / b[2]).min(1.0);
    Some(Fit {
        text: text.to_string(),
        height: height * k,
        b: b.map(|v| v * k),
    })
}

impl Fit {
    fn w(&self) -> f64 {
        self.b[2]
    }
    /// Napis poziomy ze środkiem w (cx, cy).
    fn at(&self, cx: f64, cy: f64) -> Label {
        let t = layout(Font::Sans, &self.text, self.height);
        Label {
            text: self.text.clone(),
            d: t.svg_path(
                [cx - self.b[2] / 2.0, cy - (self.b[1] + self.b[3]) / 2.0],
                false,
            ),
        }
    }
    /// Napis pionowy (czytany od dołu) ze środkiem w (cx, cy).
    fn vertical(&self, cx: f64, cy: f64) -> Label {
        let t = layout(Font::Sans, &self.text, self.height);
        Label {
            text: self.text.clone(),
            d: t.svg_path(
                [cx + (self.b[1] + self.b[3]) / 2.0, cy - self.b[2] / 2.0],
                true,
            ),
        }
    }
}

/// Buduje płytkę o wymiarach `width` × `height` razem z etykietami.
pub fn build(s: &Spec) -> Result<Plate, String> {
    for (k, v) in [("width", s.width), ("height", s.height)] {
        if !(MIN_SIZE..=MAX_SIZE).contains(&v) {
            return Err(format!("{k}: {MIN_SIZE}–{MAX_SIZE} mm"));
        }
    }
    if !(1.0..=20.0).contains(&s.label_height) {
        return Err("label_height: 1–20 mm".into());
    }
    let (ax, ay) = s.axes()?;
    let xs = ax
        .map(|a| a.values())
        .transpose()
        .map_err(|e| format!("x: {e}"))?;
    let ys = ay
        .map(|a| a.values())
        .transpose()
        .map_err(|e| format!("y: {e}"))?;
    let mut p = Plate {
        fill: s.default_mode() == LayerMode::Fill,
        ..Default::default()
    };
    // wysokość pasa napisu z ogonkami i odstępem
    let lh = s.label_height;
    let band = lh * 1.7;
    let mut small = false;
    let mut top = s.height;
    if let Some(t) = s
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty() && s.labels)
    {
        if let Some(f) = fit(t, lh, s.width) {
            small |= f.height < 1.5;
            p.labels.push(f.at(f.w() / 2.0, top - band / 2.0));
            top -= band;
        }
    }
    let (mut left, mut bottom) = (0.0, 0.0);
    // etykiety osi Y: tytuł pionowo, wartości przy wierszach
    let y_fits: Vec<Fit> = match (&ys, s.labels) {
        (Some(v), true) => v
            .iter()
            .filter_map(|v| fit(&v.to_string(), lh, s.width * 0.25))
            .collect(),
        _ => Vec::new(),
    };
    let y_w = y_fits.iter().map(Fit::w).fold(0.0, f64::max);
    if !y_fits.is_empty() {
        left = band + lh * 0.5 + y_w + lh * 0.7;
    }
    if s.labels {
        bottom = match s.kind {
            TestKind::Kerf => band,
            _ => 2.0 * band,
        };
    }
    let (gw, gh) = (s.width - left, top - bottom);
    let cols = xs.as_ref().map_or(1, Vec::len);
    let rows = ys.as_ref().map_or(1, Vec::len);
    let (pw, ph) = (gw / cols as f64, gh / rows as f64);
    // odstęp między polami: 15 % kroku, najwyżej 5 mm
    let (gx, gy) = ((pw * 0.15).min(5.0), (ph * 0.15).min(5.0));
    let cw = (gw - gx * (cols as f64 - 1.0)) / cols as f64;
    let ch = (gh - gy * (rows as f64 - 1.0)) / rows as f64;
    if cw < 1.0 || ch < 1.0 {
        return Err(format!(
            "pola wyszłyby mniejsze niż 1 mm ({:.2} × {:.2}) — zwiększ płytkę, zmniejsz etykiety albo liczbę kroków",
            cw.max(0.0),
            ch.max(0.0)
        ));
    }
    let col_x = |i: usize| left + i as f64 * (cw + gx);
    let row_y = |j: usize| bottom + j as f64 * (ch + gy);

    match s.kind {
        TestKind::Kerf => {
            if !(2..=100).contains(&s.strips) {
                return Err("strips: 2–100".into());
            }
            let sw = s.width / f64::from(s.strips);
            if sw < 1.0 {
                return Err("paski węższe niż 1 mm — zmniejsz strips albo zwiększ width".into());
            }
            // paski jako linie otwarte, potem obrys — części nie wypadną przed końcem
            let mut d = Vec::new();
            for i in 1..s.strips {
                let x = f64::from(i) * sw;
                d.push(line(x, bottom, x, top));
            }
            d.push(rect(0.0, bottom, s.width, top));
            p.cells.push(Cell {
                d: d.join(" "),
                x: None,
                y: None,
                cut: CutOverride {
                    kerf: Some(0.0),
                    ..Default::default()
                },
            });
            if s.labels {
                let t = format!("{} mm / {}", n(s.width), s.strips);
                if let Some(f) = fit(&t, lh, s.width) {
                    small |= f.height < 1.5;
                    p.labels.push(f.at(f.w() / 2.0, band / 2.0));
                }
            }
        }
        TestKind::Focus if s.tilt => {
            // jedna linia i podziałka; wartości to wysokość materiału w danym miejscu
            let xs = xs.as_ref().expect("oś X");
            let k = xs.len().max(2) - 1;
            let y = bottom + gh * 0.6;
            p.cells.push(Cell {
                d: line(0.0, y, s.width, y),
                x: None,
                y: None,
                cut: CutOverride::default(),
            });
            let mut ticks = Vec::new();
            for i in 0..xs.len() {
                let x = s.width * i as f64 / k as f64;
                ticks.push(line(x, bottom, x, bottom + gh * 0.35));
            }
            p.labels.push(Label {
                text: "|".into(),
                d: ticks.join(" "),
            });
        }
        _ => {
            for j in 0..rows {
                // wiersze naprzemiennie w obie strony: krótsze przejazdy
                for c in 0..cols {
                    let i = if j % 2 == 0 { c } else { cols - 1 - c };
                    let mut cut = CutOverride::default();
                    let (xv, yv) = (xs.as_ref().map(|v| v[i]), ys.as_ref().map(|v| v[j]));
                    if let (Some(a), Some(v)) = (ax, xv) {
                        a.param.set(&mut cut, v);
                    }
                    if let (Some(a), Some(v)) = (ay, yv) {
                        a.param.set(&mut cut, v);
                    }
                    let (x0, y0) = (col_x(i), row_y(j));
                    let (x1, y1) = (x0 + cw, y0 + ch);
                    let d = match s.kind {
                        // cztery paski z przerwami: poszarpane krawędzie widać na każdym
                        TestKind::ScanOffset => (0..4)
                            .map(|b| {
                                let w = cw / 7.0;
                                let x = x0 + 2.0 * f64::from(b) * w;
                                rect(x, y0, x + w, y1)
                            })
                            .collect::<Vec<_>>()
                            .join(" "),
                        TestKind::Focus => line((x0 + x1) / 2.0, y0, (x0 + x1) / 2.0, y1),
                        _ => rect(x0, y0, x1, y1),
                    };
                    p.cells.push(Cell {
                        d,
                        x: xv,
                        y: yv,
                        cut,
                    });
                }
            }
        }
    }
    if s.labels {
        if let (Some(a), Some(v)) = (ax, &xs) {
            // wszystkie wartości osi tą samą wysokością
            let tilt = s.kind == TestKind::Focus && s.tilt;
            let step = if tilt {
                s.width / (v.len().max(2) - 1) as f64
            } else {
                cw + gx
            };
            let widest = v
                .iter()
                .filter_map(|v| fit(&v.to_string(), lh, f64::MAX))
                .map(|f| f.w())
                .fold(0.0, f64::max);
            let h = lh * (step * 0.85 / widest).min(1.0);
            small |= h < 1.5;
            for (i, v) in v.iter().enumerate() {
                if let Some(f) = fit(&v.to_string(), h, f64::MAX) {
                    let cx = if tilt {
                        // skrajne napisy mieszczą się w płytce
                        (i as f64 * step).clamp(f.w() / 2.0, s.width - f.w() / 2.0)
                    } else {
                        (col_x(i) + cw / 2.0).clamp(f.w() / 2.0, s.width - f.w() / 2.0)
                    };
                    p.labels.push(f.at(cx, band * 1.5));
                }
            }
            if let Some(f) = fit(a.param.title(s.lang), lh, gw) {
                small |= f.height < 1.5;
                p.labels.push(f.at(left + gw / 2.0, band / 2.0));
            }
        }
        if let (Some(a), Some(_)) = (ay, &ys) {
            let k = y_fits
                .iter()
                .map(|f| (ch + gy) * 0.8 / (f.b[3] - f.b[1]))
                .fold(1.0, f64::min);
            for (j, f) in y_fits.iter().enumerate() {
                if let Some(f) = fit(&f.text, f.height * k, f64::MAX) {
                    small |= f.height < 1.5;
                    p.labels
                        .push(f.at(left - lh * 0.7 - f.w() / 2.0, row_y(j) + ch / 2.0));
                }
            }
            if let Some(f) = fit(a.param.title(s.lang), lh, gh) {
                small |= f.height < 1.5;
                p.labels.push(f.vertical(band / 2.0, bottom + gh / 2.0));
            }
        }
    }
    p.small_labels = small;
    Ok(p)
}

/// Metoda pomiaru kerfu (REQ-07-103).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum KerfMethod {
    /// Paski złożone razem: suma ich szerokości.
    Strips,
    /// Wycięta część: jej wymiar.
    Part,
    /// Otwór po wyciętej części.
    Hole,
}

/// Szerokość szczeliny z pomiaru, mm.
pub fn kerf_width(m: KerfMethod, nominal: f64, measured: f64, cuts: u32) -> Result<f64, String> {
    if !(nominal > 0.0 && measured > 0.0 && nominal.is_finite() && measured.is_finite()) {
        return Err("nominal i measured: > 0 mm".into());
    }
    let k = match m {
        KerfMethod::Strips => {
            if cuts == 0 {
                return Err("cuts: liczba pasków ≥ 1".into());
            }
            (nominal - measured) / f64::from(cuts)
        }
        KerfMethod::Part => nominal - measured,
        KerfMethod::Hole => measured - nominal,
    };
    if k < 0.0 {
        return Err(match m {
            KerfMethod::Hole => "otwór nie może być mniejszy od wymiaru nominalnego — sprawdź pomiar i czy warstwa miała kerf 0",
            _ => "część nie może być większa od wymiaru nominalnego — sprawdź pomiar i czy warstwa miała kerf 0",
        }
        .into());
    }
    if k > 5.0 {
        return Err(format!(
            "kerf {k:.2} mm jest nierealnie duży — sprawdź pomiar"
        ));
    }
    Ok(k)
}
