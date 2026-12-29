//! Powierzchnia przedmiotu → osie maszyny (ADR 0024 §1, §3): obrotnica i podajnik.
//!
//! Plan jest w mm powierzchni. Tutaj Y zamienia się na ruch osi z silnikiem, a prędkość tak,
//! żeby wiązka szła po powierzchni z prędkością z warstwy.

use bc_doc::{FeederAxis, FeederSettings, RotaryAxis, RotarySettings, StartFrom};
use bc_geom::{Point, Vec2};
use bc_plan::{Job, Move};

use crate::{gcode, CompileError, Context};

/// Przelicznik współrzędnej po obwodzie (albo wzdłuż podajnika).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    /// Litera osi: `Y` albo `A`.
    pub letter: char,
    /// Ruch osi na mm powierzchni (ze znakiem).
    pub k: f64,
    /// Y, które się nie zmienia: 0, a na płycie K40 krawędź bazowania.
    pub pivot: f64,
}

impl Surface {
    /// `None` = zwykły stół. Podajnik bez silnika nie zmienia osi.
    pub fn of(r: &RotarySettings, f: &FeederSettings, pivot: f64) -> Option<Surface> {
        let (letter, k) = if r.enabled {
            let l = if r.axis == RotaryAxis::A { 'A' } else { 'Y' };
            (l, r.axis_per_mm())
        } else if f.enabled {
            match f.axis {
                FeederAxis::Y => ('Y', f.axis_per_mm),
                FeederAxis::A => ('A', f.axis_per_mm),
                FeederAxis::Manual => return None,
            }
        } else {
            return None;
        };
        Some(Surface { letter, k, pivot })
    }

    pub fn to_axis(&self, y: f64) -> f64 {
        self.pivot + (y - self.pivot) * self.k
    }

    pub fn to_surface(&self, v: f64) -> f64 {
        self.pivot + (v - self.pivot) / self.k
    }
}

/// Zadanie w jednostkach osi, liczone od punktu startu.
#[derive(Debug, Clone)]
pub(crate) struct Mapped {
    pub job: Job,
    /// Litera drugiej osi ruchów.
    pub letter: char,
    /// Ustawienie osi A przed operacją (sekcje, w których materiał stoi).
    pub turns: Vec<Option<f64>>,
    /// Mnożnik Y dla przesunięcia drugiego lasera.
    pub ky: f64,
}

fn invalid(m: &str) -> CompileError {
    CompileError::Invalid(m.into())
}

/// Przelicza zadanie; `None` = bez obrotnicy i podajnika. `board` = wysokość stołu płyty K40.
pub(crate) fn map(
    job: &Job,
    ctx: &Context,
    board: Option<f64>,
) -> Result<Option<Mapped>, CompileError> {
    let (r, f) = (&ctx.rotary, &ctx.feeder);
    if !r.enabled && !f.enabled {
        return Ok(None);
    }
    if r.enabled && f.enabled {
        return Err(invalid("obrotnica i podajnik nie działają razem"));
    }
    r.validate().map_err(CompileError::Invalid)?;
    f.validate().map_err(CompileError::Invalid)?;
    let surface = Surface::of(r, f, board.unwrap_or(0.0));
    if board.is_some() && surface.is_none_or(|s| s.letter == 'A') {
        return Err(invalid(
            "płyta K40 ma tylko osie X i Y: wybierz oś Y (silnik obrotnicy albo podajnika zamiast silnika Y)",
        ));
    }
    if r.enabled && r.travel_only && !r.indexed() && bc_plan::turns_while_cutting(job) {
        return Err(invalid(
            "obrót tylko na przejazdach: zadanie ma linie po obwodzie — użyj grawerowania liniami wzdłuż X albo osi A z sekcjami",
        ));
    }
    let staged = job.ops.iter().any(|o| o.stage.is_some());
    if r.enabled && staged && ctx.start.from == StartFrom::Absolute {
        return Err(invalid(
            "obrót tylko na przejazdach wymaga startu od zera użytkownika albo od bieżącej pozycji: ustaw głowicę nad osią przedmiotu",
        ));
    }
    let a = match board {
        Some(_) => Point::ORIGIN,
        None => gcode::job_anchor(job, &ctx.start),
    };
    let s = surface.unwrap_or(Surface {
        letter: 'Y',
        k: 1.0,
        pivot: 0.0,
    });
    let radius = r.object_diameter / 2.0;
    let flat = |p: Point| Point::new(p.x - a.x, s.to_axis(p.y - a.y));
    let mut out = job.clone();
    let mut turns = Vec::with_capacity(job.ops.len());
    let mut at = job.start;
    out.start = if staged {
        Point::new(at.x - a.x, 0.0)
    } else {
        flat(at)
    };
    for op in &mut out.ops {
        let stage = op.stage.take();
        turns.push(match stage {
            Some(g) if r.enabled => Some((g.advance - a.y) * s.k),
            Some(g) if surface.is_some() => Some(g.advance * s.k),
            _ => None,
        });
        let conv = |p: Point| match stage {
            None => flat(p),
            Some(g) if r.enabled => {
                // wiązka świeci pionowo: łuk widać z góry jako jego rzut
                Point::new(p.x - a.x, radius * ((p.y - g.base) / radius).sin())
            }
            Some(g) => Point::new(p.x - a.x, p.y - g.base),
        };
        for m in &mut op.moves {
            match m {
                Move::Travel { to, .. } => {
                    at = *to;
                    *to = conv(at);
                }
                Move::Cut { to, speed, .. } => {
                    let q = conv(*to);
                    let len = at.distance(*to);
                    if len > 1e-9 {
                        *speed *= conv(at).distance(q) / len;
                    }
                    at = *to;
                    *to = q;
                }
                Move::Dwell { .. } => {}
            }
        }
    }
    Ok(Some(Mapped {
        job: out,
        letter: if staged { 'Y' } else { s.letter },
        turns,
        ky: if staged { 1.0 } else { s.k },
    }))
}

/// Ramka zadania w układzie pliku: punkty i litera drugiej osi.
pub fn frame_points(
    job: &Job,
    ctx: &Context,
    board: Option<f64>,
    contour: bool,
) -> Result<(Vec<[f64; 2]>, char), CompileError> {
    // ramka idzie po całej powierzchni jednym ruchem; bez silnika w podajniku tylko pierwsza sekcja
    let mut one = job.clone();
    let manual = ctx.feeder.enabled && ctx.feeder.axis == FeederAxis::Manual;
    if manual {
        let first = one.ops.first().and_then(|o| o.stage);
        one.ops.retain(|o| o.stage == first);
    } else {
        one.ops.iter_mut().for_each(|o| o.stage = None);
    }
    let mut c = ctx.clone();
    c.rotary.travel_only = false;
    match map(&one, &c, board)? {
        None => Ok((gcode::frame_points(job, &ctx.start, contour), 'Y')),
        Some(m) => Ok((
            gcode::frame_points(&m.job, &bc_doc::StartSettings::default(), contour),
            m.letter,
        )),
    }
}

/// Przesunięcie w jednostkach osi.
pub(crate) fn scaled(v: Vec2, ky: f64) -> Vec2 {
    Vec2::new(v.x, v.y * ky)
}
