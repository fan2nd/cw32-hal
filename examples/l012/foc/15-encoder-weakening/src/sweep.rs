//! 1 kHz full-throttle scan. Depth is a positive magnitude, Id is negative.
pub const MAX_DEPTH: i16 = 400;
const COARSE: i16 = 40;
const FINE: i16 = 10;

#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub rpm: i32,
    pub bus_mv: u32,
    pub id: i32,
    pub iq: i32,
    pub span: u16,
}

#[derive(Clone, Copy)]
pub struct Point {
    pub id: i16,
    pub mean: Sample,
    pub peak: i32,
    pub fine: bool,
    pub done: bool,
    pub best_id: i16,
}

#[derive(Default)]
struct Window {
    ticks: i32,
    rpm: i32,
    previous: Option<i32>,
    stable: u8,
    id: i32,
    iq: i32,
    bus: u32,
    span: u32,
    peak: i32,
}

impl Window {
    fn push(&mut self, s: Sample) -> Option<(Sample, i32)> {
        self.ticks += 1;
        self.rpm += s.rpm;
        if self.stable < 2 {
            if self.ticks == 1000 {
                let avg = self.rpm / 1000;
                self.stable = if self.previous.is_some_and(|last| (avg - last).abs() <= 10) {
                    self.stable + 1
                } else {
                    0
                };
                self.previous = Some(avg);
                self.ticks = 0;
                self.rpm = 0;
            }
            return None;
        }
        self.id += s.id;
        self.iq += s.iq;
        self.bus += s.bus_mv;
        self.span += u32::from(s.span);
        self.peak = self.peak.max(s.rpm);
        if self.ticks < 3000 {
            return None;
        }
        Some((
            Sample {
                rpm: self.rpm / 3000,
                id: self.id / 3000,
                iq: self.iq / 3000,
                bus_mv: self.bus / 3000,
                span: (self.span / 3000) as u16,
            },
            self.peak,
        ))
    }
}

#[derive(Default)]
pub struct Sweep {
    depth: i16,
    fine_end: Option<i16>,
    best_depth: i16,
    best_rpm: i32,
    done: bool,
    window: Window,
}

impl Sweep {
    pub fn command(&self) -> i16 {
        -self.depth
    }

    pub fn observe(&mut self, applied: i16, s: Sample) -> Option<Point> {
        if self.done || applied != self.command() {
            return None;
        }
        let (mean, peak) = self.window.push(s)?;
        self.window = Window::default();
        let id = self.command();
        let fine = self.fine_end.is_some();
        if mean.rpm > self.best_rpm {
            self.best_rpm = mean.rpm;
            self.best_depth = self.depth;
        }
        if let Some(end) = self.fine_end {
            self.depth += FINE;
            if self.depth % COARSE == 0 {
                self.depth += FINE;
            }
            if self.depth > end {
                self.done = true;
                self.depth = self.best_depth;
            }
        } else if self.depth == MAX_DEPTH {
            self.fine_end = Some((self.best_depth + COARSE).min(MAX_DEPTH) - FINE);
            self.depth = (self.best_depth - COARSE).max(0) + FINE;
        } else {
            self.depth += COARSE;
        }
        Some(Point {
            id,
            mean,
            peak,
            fine,
            done: self.done,
            best_id: -self.best_depth,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scans_edges_and_interior_without_duplicate_points() {
        for best in [0i16, 210, 400] {
            let mut sweep = Sweep::default();
            let mut points = Vec::new();
            for _ in 0..18 {
                let id = sweep.command();
                let speed = 1000 - i32::from((best + id).abs());
                let s = Sample {
                    rpm: speed,
                    ..Default::default()
                };
                for _ in 0..5999 {
                    assert!(sweep.observe(id, s).is_none());
                }
                let row = sweep.observe(id, s).unwrap();
                assert!(!points.contains(&row.id));
                points.push(row.id);
                if row.done {
                    break;
                }
            }
            assert_eq!(points.len(), if best == 210 { 17 } else { 14 });
            assert_eq!(sweep.command(), -best);
            assert!(sweep.done);
        }
    }
}
