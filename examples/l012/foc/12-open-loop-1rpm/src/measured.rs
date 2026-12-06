//! Independent raw-encoder metrics. One fixed-size record per completed lap.
#[derive(Default, Clone, Copy)]
pub struct ResultRow {
    pub duration: u32,
    pub travel: i32,
    pub pause: u32,
    pub windows: u32,
    pub speed_sum: i32,
    pub speed_square_sum: i64,
    pub samples: u32,
    pub id_sum: i32,
    pub iq_sum: i32,
}

pub struct Measure {
    row: ResultRow,
    origin: i32,
    last: i32,
    starts: [u32; 3],
    window_time: u32,
    window_position: i32,
}

impl Measure {
    pub fn new(position: i32) -> Self {
        Self {
            row: ResultRow::default(),
            origin: position,
            last: position,
            starts: [0; 3],
            window_time: 0,
            window_position: position,
        }
    }

    pub fn sample(&mut self, dt: u32, position: i32, currents: (i16, i16)) {
        self.row.id_sum += i32::from(currents.0);
        self.row.iq_sum += i32::from(currents.1);
        self.row.samples += 1;
        self.row.duration += dt;
        self.row.travel = position - self.origin;
        let now = self.row.duration;
        // All possible two-count-wide intervals containing the latest position.
        // Preserve each interval's start as long as it also contained the previous sample.
        let delta = position - self.last;
        self.starts = core::array::from_fn(|i| {
            let old = i as i32 + delta;
            if (0..3).contains(&old) {
                self.starts[old as usize]
            } else {
                now
            }
        });
        self.last = position;
        self.row.pause = self
            .row
            .pause
            .max(now - self.starts.into_iter().min().unwrap());
        let span = now - self.window_time;
        if self.row.samples % 10 == 0 {
            // rpm x 1024 = counts * 3,750,000 / us for this 14-bit encoder.
            let speed =
                ((i64::from(position - self.window_position) * 3_750_000) / i64::from(span)) as i32;
            self.row.windows += 1;
            self.row.speed_sum += speed;
            self.row.speed_square_sum += i64::from(speed) * i64::from(speed);
            self.window_time = now;
            self.window_position = position;
        }
    }

    pub fn result(&self) -> ResultRow {
        self.row
    }
}
