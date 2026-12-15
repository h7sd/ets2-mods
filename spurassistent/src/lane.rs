//! Follows the own lane: finds it, continues it ahead and smooths it.

use crate::road_map::{norm, angle, RoadNet, Point, LaneNr};
use std::collections::{HashMap, VecDeque};

/// Distance between the support points in metres
pub const STEP: f64 = 2.0;
/// This much of the way is kept behind the truck
const BEHIND: f64 = 40.0;
/// A connection may jump sideways by this much (narrow to wide lane)
const JUMP: f64 = 1.3;
/// Over this distance the route evens out such a jump
const RUN_OUT: f64 = 40.0;
/// Half the width of the smoothing in support points
const SMOOTH: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteEnd {
    /// The route continues, it just has not been built further yet
    Pending,
    /// The lane goes in several directions here, and none is clearly straight ahead
    Junction,
    /// The map knows no continuation here
    Gap,
}

#[derive(Clone)]
pub struct Route {
    raw: Vec<Point>,
    smoothed: Vec<Point>,
    /// Heading and curvature per support point; positive curvature means a left bend
    heading: Vec<f64>,
    curvature: Vec<f64>,
    /// Piece that each raw point belongs to
    numbers: Vec<LaneNr>,
    last: LaneNr,
    last_t: f64,
    /// Next pieces that have already been decided
    plan: VecDeque<LaneNr>,
    /// Sideways remainder of the last connection, which fades over the next metres
    rest_jump: (f64, f64),
    since_jump: f64,
    pub end: RouteEnd,
    index: usize,
}

/// Position of the truck relative to the route
#[derive(Clone, Copy, Debug, Default)]
pub struct Position {
    /// Metres to the left of the lane centre
    pub left: f64,
    /// Heading of the lane
    pub heading: f64,
    /// Metres to the end of the known route
    pub rest: f64,
    /// Place on the route in metres from the first support point
    pub s: f64,
}

/// Connections that fit as well as the best one. Whatever fits clearly worse is a neighbouring lane.
fn equally_good(choice: &[(LaneNr, f64)]) -> Vec<LaneNr> {
    let limit = choice.first().map_or(0.0, |w| w.1 + if w.1 < 0.05 { 0.1 } else { 0.3 });
    choice.iter().filter(|a| a.1 < limit).map(|a| a.0).collect()
}

/// A possible way from a fork
#[derive(Clone)]
struct Way {
    /// Pieces up to the first proper road, at most over the distance `FIXED`
    pieces: Vec<LaneNr>,
    points: Vec<Point>,
    rotation: f64,
    stiffest: f64,
    /// First proper road on this way
    goal: Option<LaneNr>,
}

/// This is how far ahead it looks at a fork
const AHEAD: f64 = 90.0;
/// A decision holds for this distance, after that it looks again
const FIXED: f64 = 40.0;

/// All ways that begin with `start`, up to the given reach
fn ways(net: &RoadNet, start: LaneNr, reach: f64, remembered: &mut HashMap<LaneNr, Vec<LaneNr>>) -> Vec<Way> {
    struct Pending {
        nr: LaneNr,
        way: f64,
        pieces: usize,
        w0: f64,
        so_far: Way,
    }
    let beginning = Way { pieces: vec![start], points: Vec::new(), rotation: 0.0, stiffest: 0.0, goal: None };
    let mut pending = vec![Pending { nr: start, way: 0.0, pieces: 0, w0: net.bend(start).point_at(0.0).1, so_far: beginning }];
    let mut done = Vec::new();
    while let Some(mut o) = pending.pop() {
        let b = net.bend(o.nr);
        if net.as_road(o.nr).is_some() && o.so_far.goal.is_none() {
            o.so_far.goal = Some(o.nr);
        }
        let n = (b.length / 4.0).ceil().max(1.0) as usize;
        for i in 1..=n {
            let (q, w) = b.point_at(i as f64 / n as f64);
            let d = norm(w - o.w0);
            o.so_far.rotation += d;
            o.so_far.stiffest = o.so_far.stiffest.max(d.abs() / (b.length / n as f64).max(1.0));
            o.w0 = w;
            o.so_far.points.push(q);
            o.way += b.length / n as f64;
            if o.way >= reach {
                break;
            }
        }
        // The ways share many pieces, each connection is only looked up once
        let advance: &[LaneNr] = if o.way < reach && o.pieces < 40 {
            remembered.entry(o.nr).or_insert_with(|| {
                let (e, w) = b.point_at(1.0);
                equally_good(&net.connection(&e, w, JUMP))
            })
        } else {
            &[]
        };
        if advance.is_empty() {
            done.push(o.so_far);
            if done.len() >= 64 {
                break;
            }
            continue;
        }
        for &nr in advance {
            let mut so_far = o.so_far.clone();
            if o.way < FIXED && so_far.goal.is_none() {
                so_far.pieces.push(nr);
            }
            pending.push(Pending { nr, way: o.way, pieces: o.pieces + 1, w0: o.w0, so_far });
        }
    }
    done
}

/// At a place with several continuations, chooses the one that is clearly "straight ahead".
fn choose(net: &RoadNet, from: LaneNr, choice: &[(LaneNr, f64)]) -> Option<Vec<LaneNr>> {
    let nearby = equally_good(choice);
    if nearby.len() == 1 && net.as_road(nearby[0]).is_some() {
        return Some(nearby);
    }
    let source = net.as_road(from).map(|s| s.kind);
    let mut remembered = HashMap::new();
    let mut list: Vec<(f64, Way)> = nearby
        .iter()
        .flat_map(|&nr| ways(net, nr, AHEAD, &mut remembered))
        .map(|p| {
            let mut points = p.rotation.abs() * 3.0 + p.stiffest * 30.0;
            // If you end up on the same kind of road, you stay on your road
            if let (Some(a), Some(z)) = (source, p.goal) {
                if net.as_road(z).is_some_and(|s| s.kind != a) {
                    points += 0.35;
                }
                if net.lanes_same_direction(z) < net.lanes_same_direction(from) {
                    points += 0.35;
                }
            }
            (points, p)
        })
        .collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (best, way) = list.first()?;
    // If all possibilities continue in the same way, the choice does not matter. Otherwise the best one has
    // to be clearly ahead.
    for (others, w) in &list[1..] {
        let same = way.points.iter().zip(&w.points).take(12).all(|(a, b)| a.distance(b) < 0.8);
        if !same && others - best < 0.12 {
            return None;
        }
    }
    // Turning off is up to the person at the wheel
    (way.rotation.abs() < 0.9 && way.stiffest < 1.0 / 25.0).then(|| way.pieces.clone())
}
impl Route {
    /// Starts on the nearest lane. `None` if no lane clearly fits there.
    pub fn begin(net: &RoadNet, p: &Point, heading: f64) -> Option<Route> {
        let finds = net.search(p, heading, 1.6, 0.21);
        let first = finds.first()?;
        // At a fork several lanes lie on top of each other; the one with the best heading counts.
        let t = finds
            .iter()
            .filter(|t| t.distance < first.distance + 0.25)
            .min_by(|a, b| a.heading_error.abs().total_cmp(&b.heading_error.abs()))?;
        let mut route = Route {
            raw: Vec::new(),
            smoothed: Vec::new(),
            heading: Vec::new(),
            curvature: Vec::new(),
            numbers: Vec::new(),
            last: t.nr,
            last_t: 0.0,
            plan: VecDeque::new(),
            rest_jump: (0.0, 0.0),
            since_jump: 0.0,
            end: RouteEnd::Pending,
            index: 0,
        };
        let b = net.bend(t.nr);
        // Include a piece behind the truck, so that the smoothing is right there
        route.last_t = (t.t - BEHIND / b.length.max(1.0)).max(0.0);
        let (p0, w0) = b.point_at(route.last_t);
        for i in (1..=SMOOTH * 2).rev() {
            let d = i as f64 * STEP;
            route.raw.push(Point { x: p0.x + w0.sin() * d, y: p0.y, z: p0.z + w0.cos() * d });
            route.numbers.push(t.nr);
        }
        route.raw.push(p0);
        route.numbers.push(t.nr);
        route.lengthen(net, p, 60.0);
        Some(route)
    }

    pub fn lane(&self) -> LaneNr {
        self.numbers[self.index.min(self.numbers.len() - 1)]
    }

    /// Last piece of the known way
    pub fn last(&self) -> LaneNr {
        self.last
    }

    fn rest_raw(&self) -> f64 {
        (self.raw.len().saturating_sub(self.index + 1)) as f64 * STEP
    }

    /// Makes sure that the route reaches at least `reach` metres ahead, as far as the map allows.
    pub fn lengthen(&mut self, net: &RoadNet, p: &Point, reach: f64) {
        self.index = self.nearest_index(p);
        let mut new = false;
        while self.end == RouteEnd::Pending && self.rest_raw() < reach + (SMOOTH * 2) as f64 * STEP {
            new = true;
            let b = net.bend(self.last);
            // Move along the current piece until the next point is one step away
            let start = *self.raw.last().unwrap();
            let mut t = self.last_t;
            let dt = (0.05 / b.length).min(1.0);
            // A sideways jump between two pieces fades out smoothly
            let rest = (1.0 - (self.since_jump + STEP) / RUN_OUT).clamp(0.0, 1.0);
            let rest = rest * rest * (3.0 - 2.0 * rest);
            let pos = |t: f64| {
                let q = b.point_at(t).0;
                Point { x: q.x + self.rest_jump.0 * rest, y: q.y, z: q.z + self.rest_jump.1 * rest }
            };
            let mut q = pos(t);
            while t < 1.0 && q.distance(&start) < STEP {
                t = (t + dt).min(1.0);
                q = pos(t);
            }
            if q.distance(&start) >= STEP {
                self.last_t = t;
                self.since_jump += STEP;
                self.raw.push(q);
                self.numbers.push(self.last);
                continue;
            }
            // End of the piece: look up the connection
            let (e, w) = b.point_at(1.0);
            if self.plan.is_empty() {
                let choice = net.connection(&e, w, JUMP);
                if choice.is_empty() {
                    self.end = RouteEnd::Gap;
                    break;
                }
                self.plan = choose(net, self.last_road(net), &choice).unwrap_or_default().into();
            }
            if let Some(nr) = self.plan.pop_front() {
                let a = net.bend(nr).point_at(0.0).0;
                let old = (1.0 - self.since_jump / RUN_OUT).clamp(0.0, 1.0);
                let old = old * old * (3.0 - 2.0 * old);
                self.rest_jump = (e.x - a.x + self.rest_jump.0 * old, e.z - a.z + self.rest_jump.1 * old);
                self.since_jump = 0.0;
                self.last = nr;
                self.last_t = 0.0;
            } else {
                self.end = RouteEnd::Junction;
            }
        }
        // Cut off the old piece
        let way = self.index.saturating_sub((BEHIND / STEP) as usize);
        if way > 20 {
            self.raw.drain(..way);
            self.numbers.drain(..way);
            self.index -= way;
            new = true;
        }
        if new || self.smoothed.len() != self.raw.len() {
            self.smooth();
        }
    }

    fn last_road(&self, net: &RoadNet) -> LaneNr {
        self.numbers.iter().rev().copied().find(|&n| net.as_road(n).is_some()).unwrap_or(self.last)
    }

    /// The map joins pieces whose curvature jumps. A truck cannot drive that, so it is smoothed. The second
    /// pass compensates that smoothing pulls bends to the inside.
    fn smooth(&mut self) {
        let once = |v: &[Point]| -> Vec<Point> {
            let n = v.len();
            (0..n)
                .map(|i| {
                    let h = SMOOTH.min(i).min(n - 1 - i);
                    let (mut x, mut y, mut z, mut g) = (0.0, 0.0, 0.0, 0.0);
                    for j in i - h..=i + h {
                        let w = (h + 1) as f64 - (j as f64 - i as f64).abs();
                        x += v[j].x * w;
                        y += v[j].y * w;
                        z += v[j].z * w;
                        g += w;
                    }
                    Point { x: x / g, y: y / g, z: z / g }
                })
                .collect()
        };
        let a = once(&self.raw);
        let b = once(&a);
        self.smoothed = a
            .iter()
            .zip(&b)
            .map(|(a, b)| Point { x: 2.0 * a.x - b.x, y: a.y, z: 2.0 * a.z - b.z })
            .collect();
        let n = self.smoothed.len();
        self.heading = (0..n)
            .map(|i| {
                let (a, b) = (&self.smoothed[i.saturating_sub(1)], &self.smoothed[(i + 1).min(n - 1)]);
                angle(b.x - a.x, b.z - a.z)
            })
            .collect();
        let raw: Vec<f64> = (0..n)
            .map(|i| {
                let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
                let way = self.smoothed[a].distance(&self.smoothed[i]) + self.smoothed[i].distance(&self.smoothed[b]);
                norm(self.heading[b] - self.heading[a]) / way.max(0.5)
            })
            .collect();
        self.curvature = (0..n)
            .map(|i| {
                let (a, b) = (i.saturating_sub(2), (i + 3).min(n));
                raw[a..b].iter().sum::<f64>() / (b - a) as f64
            })
            .collect();
    }

    fn nearest_index(&self, p: &Point) -> usize {
        let from = self.index.saturating_sub(10);
        let until = (self.index + 40).min(self.raw.len());
        (from..until)
            .min_by(|&a, &b| self.raw[a].distance(p).total_cmp(&self.raw[b].distance(p)))
            .unwrap_or(self.index)
    }

    pub fn position(&self, p: &Point) -> Position {
        let v = if self.smoothed.len() == self.raw.len() { &self.smoothed } else { &self.raw };
        let n = v.len();
        if n < 2 {
            return Position::default();
        }
        let nearby = self.nearest_index(p);
        let mut best = (f64::MAX, 0usize, 0.0f64);
        for i in nearby.saturating_sub(2)..(nearby + 2).min(n - 1) {
            let (a, b) = (&v[i], &v[i + 1]);
            let (dx, dz) = (b.x - a.x, b.z - a.z);
            let l2 = (dx * dx + dz * dz).max(1e-9);
            let u = (((p.x - a.x) * dx + (p.z - a.z) * dz) / l2).clamp(0.0, 1.0);
            let d = (a.x + u * dx - p.x).hypot(a.z + u * dz - p.z);
            if d < best.0 {
                best = (d, i, u);
            }
        }
        let (_, i, u) = best;
        let w = self.heading[i] + u * norm(self.heading[i + 1] - self.heading[i]);
        let (qx, qz) = (v[i].x + u * (v[i + 1].x - v[i].x), v[i].z + u * (v[i + 1].z - v[i].z));
        Position {
            // to the left of the heading w is (-cos w, sin w)
            left: -(p.x - qx) * w.cos() + (p.z - qz) * w.sin(),
            heading: norm(w),
            rest: ((n - 1 - i) as f64 - u) * STEP,
            s: (i as f64 + u) * STEP,
        }
    }

    /// Curvature at the place `s`, averaged between the support points
    pub fn curvature(&self, s: f64) -> f64 {
        let n = self.curvature.len();
        if n < 2 {
            return 0.0;
        }
        let f = (s / STEP).clamp(0.0, (n - 1) as f64);
        let i = (f as usize).min(n - 2);
        self.curvature[i] + (f - i as f64) * (self.curvature[i + 1] - self.curvature[i])
    }

    /// Strongest curvature between two places
    pub fn strongest_curvature(&self, from: f64, until: f64) -> f64 {
        let i = |s: f64| ((s / STEP).max(0.0) as usize).min(self.curvature.len().saturating_sub(1));
        self.curvature.get(i(from)..=i(until.max(from))).unwrap_or(&[]).iter().fold(0.0, |m: f64, k| m.max(k.abs()))
    }

    /// Unsmoothed lane centre, for measuring in the simulation
    pub fn support_points(&self) -> &[Point] {
        &self.raw
    }
}
