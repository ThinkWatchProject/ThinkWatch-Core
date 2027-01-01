//! Independent regularized discriminant over numeric choices. Each row has
//! equal mass, regardless of how many numbers a particular prompt requested.
use super::Snapshot;
use tw_api::FingerprintMatch;

pub(crate) fn numbers(text: &str) -> Vec<u16> {
    let mut best = Vec::new();
    for part in text.split(char::is_alphabetic) {
        let run: Vec<_> = part
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|s| s.parse::<u16>().ok())
            .filter(|n| (1..=355).contains(n))
            .collect();
        if run.len() > best.len() {
            best = run;
        }
    }
    best
}

// Autocorrelation and near-neighbour rates help reject counters and
// independently generated noise. Use medians to tolerate one odd sample.
pub(super) fn plausible(rows: &[Vec<u16>]) -> bool {
    let mut stats = [Vec::new(), Vec::new(), Vec::new()];
    for row in rows {
        let n = row.len() as f64;
        let avg = row.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
        let offset = |x: u16| f64::from(x) - avg;
        let var = row.iter().map(|&x| offset(x).powi(2)).sum::<f64>() / n;
        if var == 0. {
            return false;
        }
        let r = row
            .windows(2)
            .map(|x| offset(x[0]) * offset(x[1]))
            .sum::<f64>()
            / ((n - 1.) * var);
        let near = |lag| {
            row.iter()
                .zip(row.iter().skip(lag))
                .filter(|(x, y)| x.abs_diff(**y) <= 20)
                .count() as f64
        };
        stats[0].push(r);
        stats[1].push(near(1) / (n - 1.));
        stats[2].push((near(1) + near(2) + near(3)) / (3. * n - 6.));
    }
    stats
        .into_iter()
        .zip([-0.23, 0.05, 0.085])
        .any(|(mut a, limit)| {
            a.sort_by(f64::total_cmp);
            (a[(a.len() - 1) / 2] + a[a.len() / 2]) * 0.5 <= limit
        })
}

const D: usize = 355 + 64 + 10 + 64;
type Row = [f32; D];

fn features(row: &[u16]) -> Row {
    let mut x: Row = [0.5; D];
    let mut previous = None;
    for (i, &value) in row.iter().enumerate() {
        let v = usize::from(value);
        let bin = (v - 1) * 16 / 355;
        x[v - 1] += 1.;
        x[355 + (4 * i / row.len()) * 16 + bin] += 1.;
        x[419 + v % 10] += 1.;
        if let Some(prev) = previous {
            x[429 + prev * 8 + bin / 2] += 1.;
        }
        previous = Some(bin / 2);
    }
    for v in &mut x {
        *v = v.sqrt();
    }
    x
}

fn dot(a: &Row, b: &Row) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
fn add(x: &mut Row, y: &Row, weight: f32) {
    for (a, b) in x.iter_mut().zip(y) {
        *a += weight * b;
    }
}

pub(super) struct Classifier {
    center: Row,
    scale: Row,
    means: Vec<(String, Row)>,
    residuals: Vec<Row>,
}

impl Classifier {
    pub(super) fn fit(bank: &Snapshot) -> Self {
        let mut rows: Vec<_> = bank
            .groups
            .values()
            .flatten()
            .map(|s| features(s))
            .collect();
        let mut center = [0.; D];
        let w = 1. / rows.len() as f32;
        for x in &rows {
            add(&mut center, x, w);
        }
        let mut scale = [0.; D];
        for x in &mut rows {
            add(x, &center, -1.);
            for (s, v) in scale.iter_mut().zip(x) {
                *s += *v * (*v) * w;
            }
        }
        for s in &mut scale {
            *s = 1. / s.sqrt().max(0.03);
        }
        let mut model = Self {
            center,
            scale,
            means: Vec::new(),
            residuals: Vec::new(),
        };
        let mut offset = 0;
        for (id, group) in &bank.groups {
            let batch = &mut rows[offset..offset + group.len()];
            offset += group.len();
            let mut mean = [0.; D];
            for x in batch.iter_mut() {
                model.normalize(x);
                add(&mut mean, x, 1. / group.len() as f32);
            }
            for x in batch {
                add(x, &mean, -1.);
            }
            model.means.push((id.clone(), mean));
        }
        model.residuals = rows;
        model
    }
    fn normalize(&self, x: &mut Row) {
        for (v, s) in x.iter_mut().zip(&self.scale) {
            *v *= s;
        }
        for (range, mass) in [
            (0..355, 0.70),
            (355..419, 0.12),
            (419..429, 0.05),
            (429..D, 0.13),
        ] {
            let part = &mut x[range];
            let denom = part.iter().map(|v| v * v).sum::<f32>().max(1e-8);
            let factor = (mass / denom).sqrt();
            for v in part {
                *v *= factor;
            }
        }
    }

    pub(super) fn rank(&self, answers: &[Vec<u16>]) -> Vec<FingerprintMatch> {
        let mut probe = [0.; D];
        for row in answers {
            let mut v = features(row);
            add(&mut v, &self.center, -1.);
            self.normalize(&mut v);
            add(&mut probe, &v, 1. / answers.len() as f32);
        }
        // Solve (X'X + ridge I)u = probe by conjugate gradients. Avoid a
        // cubic matrix inversion on startup, including on low-power clients.
        let ridge = self.residuals.len() as f32 * 0.0006;
        let mut direction = probe;
        let mut u = [0.; D];
        let mut norm = dot(&probe, &probe);
        for _ in 0..12 {
            if norm < 1e-9 {
                break;
            }
            let mut y = [0.; D];
            add(&mut y, &direction, ridge);
            for row in &self.residuals {
                add(&mut y, row, dot(row, &direction));
            }
            let step = norm / dot(&direction, &y);
            add(&mut u, &direction, step);
            add(&mut probe, &y, -step);
            let next = dot(&probe, &probe);
            let old = direction;
            direction = probe;
            add(&mut direction, &old, next / norm);
            norm = next;
        }
        let mut out: Vec<_> = self
            .means
            .iter()
            .map(|(id, mean)| FingerprintMatch {
                model: id.clone(),
                score: f64::from(dot(&u, mean) / dot(mean, mean).max(1e-8).sqrt()),
            })
            .collect();
        let n = out.len() as f64;
        let avg = out.iter().map(|m| m.score).sum::<f64>() / n;
        let sd = (out.iter().map(|m| (m.score - avg).powi(2)).sum::<f64>() / n)
            .sqrt()
            .max(1e-12);
        for item in &mut out {
            item.score = (item.score - avg) / sd;
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score));
        out.truncate(3);
        out
    }
}
