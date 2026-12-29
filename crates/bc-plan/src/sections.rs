//! Obrotnica i podajnik w planie (ADR 0024 §2–4): korekta stożka i podział na sekcje.
//!
//! Zadanie zostaje w mm powierzchni. Kolejność sekcji i korekta stożka są w planie, żeby podgląd,
//! czas i „rozpocznij od tego miejsca” pokazywały to, co zrobi maszyna.

use std::collections::BTreeMap;

use bc_doc::rotary::MAX_SECTIONS;
use bc_doc::{Document, FeederAxis, RotaryAxis, StartFrom, Taper};
use bc_geom::Point;

use crate::job::{Job, Move, Op, Stage, Warning};
use crate::PlanError;

/// Najdłuższy odcinek po korekcie stożka, mm wzdłuż osi.
const TAPER_STEP: f64 = 1.0;
const EPS: f64 = 1e-6;

/// Korekta stożka i sekcje według ustawień dokumentu.
pub(crate) fn apply(doc: &Document, job: &mut Job) -> Result<(), PlanError> {
    let (r, f) = (&doc.rotary, &doc.feeder);
    if r.enabled {
        r.validate()
            .map_err(|e| PlanError::Invalid(format!("obrotnica: {e}")))?;
        if let Some(t) = &r.taper {
            taper(job, t, r.object_diameter);
        }
        let Some([_, y0, _, y1]) = job.stats().bbox else {
            return Ok(());
        };
        if y1 - y0 > r.circumference() + 0.01 {
            job.warnings.push(Warning::new(
                "rotary_overlap",
                format!(
                    "projekt ma {:.1} mm po obwodzie, a obwód przedmiotu to {:.1} mm — grawer zajdzie na siebie",
                    y1 - y0,
                    r.circumference()
                ),
                None,
                Vec::new(),
            ));
        }
        if r.travel_only && r.axis == RotaryAxis::Y && turns_while_cutting(job) {
            job.warnings.push(Warning::new(
                "rotary_turns_while_cutting",
                "obrót tylko na przejazdach: w tym zadaniu są linie po obwodzie, których na osi Y nie da się wypalić bez obracania — użyj grawerowania liniami wzdłuż X albo osi A z sekcjami",
                None,
                Vec::new(),
            ));
        }
        if r.section > 0.0 {
            let half = r.section / 2.0;
            split(job, y0, r.section, |lo| {
                r.indexed().then_some(Stage {
                    base: lo + half,
                    advance: lo + half,
                })
            })?;
        }
    } else if f.enabled {
        f.validate()
            .map_err(|e| PlanError::Invalid(format!("podajnik: {e}")))?;
        let Some([_, y0, ..]) = job.stats().bbox else {
            return Ok(());
        };
        // start bezwzględny: sekcje od krawędzi stołu, więc materiał przesuwa się o ich wielokrotność
        let s0 = if doc.start.from == StartFrom::Absolute {
            -job.origin.y
        } else {
            y0
        };
        split(job, s0, f.section, |lo| {
            (f.axis != FeederAxis::Y).then_some(Stage {
                base: lo,
                advance: lo - s0,
            })
        })?;
        if f.axis == FeederAxis::Manual {
            let mut at = 0.0;
            for op in &mut job.ops {
                let to = op.stage.map_or(0.0, |s| s.advance);
                if (to - at).abs() > EPS {
                    let feed = format!("Przesuń materiał o {:.1} mm", to - at);
                    op.pause = Some(match op.pause.take() {
                        Some(m) => format!("{feed}; {m}"),
                        None => feed,
                    });
                    at = to;
                }
            }
        }
    }
    Ok(())
}

/// Czy wiązka świeci w ruchu po obwodzie.
pub fn turns_while_cutting(job: &Job) -> bool {
    job.segments()
        .iter()
        .any(|s| s.power > 0.0 && (s.to.y - s.from.y).abs() > 1e-4)
}

/// Stożek: łuk po obwodzie ma mieć w każdym miejscu długość z projektu, więc przy mniejszej
/// średnicy przedmiot obraca się więcej. Środek projektu zostaje na tworzącej.
fn taper(job: &mut Job, t: &Taper, reference: f64) {
    let Some([_, y0, _, y1]) = job.stats().bbox else {
        return;
    };
    let mid = (y0 + y1) / 2.0;
    let ox = job.origin.x;
    let warp = |p: Point| Point::new(p.x, mid + (p.y - mid) * reference / t.at(p.x + ox));
    // głowica stoi tam, gdzie stała: pierwszy ruch prowadzi już do punktu po korekcie
    let mut at = job.start;
    for op in &mut job.ops {
        let mut out = Vec::with_capacity(op.moves.len());
        for m in &op.moves {
            match *m {
                Move::Travel { to, lift } => {
                    out.push(Move::Travel { to: warp(to), lift });
                    at = to;
                }
                Move::Cut { to, power, speed } => {
                    let d = to - at;
                    let n = (d.x.abs() / TAPER_STEP).ceil().clamp(1.0, 10_000.0) as usize;
                    let len = d.hypot() / n as f64;
                    let mut prev = warp(at);
                    for i in 1..=n {
                        let q = warp(at + d * (i as f64 / n as f64));
                        // prędkość na powierzchni jak w warstwie
                        let k = if len > EPS {
                            prev.distance(q) / len
                        } else {
                            1.0
                        };
                        out.push(Move::Cut {
                            to: q,
                            power,
                            speed: speed * k,
                        });
                        prev = q;
                    }
                    at = to;
                }
                Move::Dwell { .. } => out.push(*m),
            }
        }
        op.moves = out;
    }
}

#[derive(Default)]
struct Bucket {
    moves: Vec<Move>,
    at: Option<Point>,
    burns: bool,
}

impl Bucket {
    fn go(&mut self, from: Point, lift: bool) {
        if self.at.is_none_or(|p| p.distance(from) > EPS) {
            self.moves.push(Move::Travel { to: from, lift });
            self.at = Some(from);
        }
    }
}

/// Tnie zadanie na pasy wysokości `h` od `s0`; każdy pas kończy się przed następnym.
fn split(
    job: &mut Job,
    s0: f64,
    h: f64,
    stage: impl Fn(f64) -> Option<Stage>,
) -> Result<(), PlanError> {
    let Some([.., y1]) = job.stats().bbox else {
        return Ok(());
    };
    let n = ((y1 - s0) / h - 1e-9).ceil().max(1.0);
    if n > MAX_SECTIONS as f64 {
        return Err(PlanError::Invalid(format!(
            "za dużo sekcji ({n:.0}, najwyżej {MAX_SECTIONS}) — zwiększ wysokość sekcji"
        )));
    }
    let last = n as usize - 1;
    let of = |y: f64| (((y - s0) / h + 1e-9).floor().max(0.0) as usize).min(last);
    let mut sections: BTreeMap<usize, Vec<Op>> = BTreeMap::new();
    let mut at = job.start;
    for op in &job.ops {
        let mut buckets: BTreeMap<usize, Bucket> = BTreeMap::new();
        let mut lift = false;
        for m in &op.moves {
            match *m {
                Move::Travel { to, lift: l } => {
                    lift |= l;
                    at = to;
                }
                Move::Cut { to, power, speed } => {
                    let d = to - at;
                    let (a, b) = (of(at.y.min(to.y)), of(at.y.max(to.y)));
                    let mut ts: Vec<f64> = (a + 1..=b)
                        .map(|j| (s0 + j as f64 * h - at.y) / d.y)
                        .filter(|t| *t > 1e-9 && *t < 1.0 - 1e-9)
                        .collect();
                    ts.sort_by(f64::total_cmp);
                    ts.push(1.0);
                    let mut t0 = 0.0;
                    for t in ts {
                        let (p, q) = (at + d * t0, if t == 1.0 { to } else { at + d * t });
                        let k = buckets.entry(of((p.y + q.y) / 2.0)).or_default();
                        k.go(p, lift);
                        k.moves.push(Move::Cut {
                            to: q,
                            power,
                            speed,
                        });
                        k.at = Some(q);
                        k.burns |= power > 0.0;
                        t0 = t;
                    }
                    lift = false;
                    at = to;
                }
                Move::Dwell { power, .. } => {
                    let k = buckets.entry(of(at.y)).or_default();
                    k.go(at, lift);
                    k.moves.push(*m);
                    k.burns |= power > 0.0;
                    lift = false;
                }
            }
        }
        let mut pause = op.pause.clone();
        for (j, k) in buckets.into_iter().filter(|(_, k)| k.burns) {
            sections.entry(j).or_default().push(Op {
                moves: k.moves,
                pause: pause.take(),
                stage: stage(s0 + j as f64 * h),
                ..Op {
                    moves: Vec::new(),
                    ..op.clone()
                }
            });
        }
    }
    job.ops = sections.into_values().flatten().collect();
    Ok(())
}
