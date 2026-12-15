//! Turns the map files of the game into a network of lanes.
//!
//! Axes as in the game: x to the east, y up, z to the south. Angles count counterclockwise seen from above,
//! 0 is north (as in the telemetry).

use crate::archive::Game;
use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

pub const LANE_WIDTH: f64 = 4.5;
/// Edge length of a search cell in metres
const GRID: f64 = 100.0;
/// Flag bit of a road: left-hand traffic
const LEFT_HAND_TRAFFIC: u32 = 1 << 15;
const HEADER: usize = 4 + 8 + 40; // Kind, identifier, bounding box
const MAX_CELLS: i32 = 60;

pub fn angle(dx: f64, dz: f64) -> f64 {
    (-dx).atan2(-dz)
}

/// Bring to (-π, π]
pub fn norm(mut w: f64) -> f64 {
    w %= 2.0 * PI;
    if w > PI {
        w -= 2.0 * PI
    } else if w <= -PI {
        w += 2.0 * PI
    }
    w
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Point {
    pub fn distance(&self, b: &Point) -> f64 {
        (self.x - b.x).hypot(self.z - b.z)
    }
}

/// A lane in the cross section of a road kind
#[derive(Clone, Copy, Debug)]
pub struct LanePosition {
    /// Metres to the right of the road line (seen in the direction of the road)
    pub right: f64,
    pub forwards: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RoadKind {
    pub name: String,
    pub lanes: Vec<LanePosition>,
}

#[derive(Clone, Copy)]
pub struct Road {
    p: [[i32; 3]; 2],
    d: [[f32; 3]; 2],
    length: f32,
    pub kind: u16,
    /// Kind of the road before it. If its width differs, the game blends it over the whole length of this
    /// road.
    previous: u16,
    left: bool,
}

/// Drive line inside a junction
#[derive(Clone, Copy)]
pub struct DriveLine {
    p: [[f32; 3]; 2],
    d: [[f32; 3]; 2],
    length: f32,
}

#[derive(Clone, Copy)]
pub struct Junction {
    model: u16,
    p: [i32; 3],
    origin: [f32; 3],
    cos: f32,
    sin: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct LaneNr {
    pub piece: u32,
    pub under: u16,
}

/// A lane as a curve in space, followed in driving direction
#[derive(Clone, Copy)]
pub struct Bend {
    p0: [f64; 3],
    d0: [f64; 3],
    p1: [f64; 3],
    d1: [f64; 3],
    pub length: f64,
    right: f64,
    /// Extra offset at the beginning, fades smoothly to zero by the end
    right_at_start: f64,
    backwards: bool,
}

impl Bend {
    /// Point and driving direction at `t` from 0 (beginning) to 1 (end)
    pub fn point_at(&self, t: f64) -> (Point, f64) {
        let t = if self.backwards { 1.0 - t } else { t };
        let (t2, t3) = (t * t, t * t * t);
        let (a, b, c, d) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, 3.0 * t2 - 2.0 * t3, t3 - t2);
        let (a1, b1, c1, d1) = (6.0 * t2 - 6.0 * t, 3.0 * t2 - 4.0 * t + 1.0, 6.0 * t - 6.0 * t2, 3.0 * t2 - 2.0 * t);
        let m = self.length;
        let pos = |i: usize| a * self.p0[i] + b * m * self.d0[i] + c * self.p1[i] + d * m * self.d1[i];
        let way = |i: usize| a1 * self.p0[i] + b1 * m * self.d0[i] + c1 * self.p1[i] + d1 * m * self.d1[i];
        let (dx, dz) = (way(0), way(2));
        let n = dx.hypot(dz).max(1e-9);
        // to the right of (dx, dz) is (-dz, dx)
        let (rx, rz) = (-dz / n, dx / n);
        let right = self.right + self.right_at_start * a;
        let lateral = self.right_at_start * a1;
        let p = Point { x: pos(0) + rx * right, y: pos(1), z: pos(2) + rz * right };
        let w = angle(dx + rx * lateral, dz + rz * lateral);
        (p, if self.backwards { norm(w + PI) } else { w })
    }

    /// Nearest point: (t, distance in the plane)
    pub fn nearest(&self, p: &Point) -> (f64, f64) {
        let n = (self.length / 8.0).ceil().clamp(4.0, 40.0) as usize;
        let ab = |t: f64| self.point_at(t).0.distance(p);
        let (mut best, mut d) = (0.0, f64::MAX);
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let e = ab(t);
            if e < d {
                (best, d) = (t, e);
            }
        }
        let mut step = 0.5 / n as f64;
        while step * self.length > 0.01 {
            for t in [best - step, best + step] {
                let t = t.clamp(0.0, 1.0);
                let e = ab(t);
                if e < d {
                    (best, d) = (t, e);
                }
            }
            step *= 0.5;
        }
        (best, d)
    }
}

#[derive(Default)]
pub struct RoadNet {
    pub kinds: Vec<RoadKind>,
    pub roads: Vec<Road>,
    models: Vec<Vec<DriveLine>>,
    model_names: Vec<String>,
    pub junctions: Vec<Junction>,
    fields: HashMap<(i32, i32), Vec<u32>>,
    pub report: String,
}

/// Result of the lane search
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub nr: LaneNr,
    pub t: f64,
    pub distance: f64,
    pub heading_error: f64,
}

impl RoadNet {
    pub fn as_road(&self, nr: LaneNr) -> Option<&Road> {
        self.roads.get(nr.piece as usize)
    }

    pub fn kind_name(&self, nr: LaneNr) -> &str {
        self.as_road(nr).map_or("junction", |s| &self.kinds[s.kind as usize].name)
    }

    /// Name of the road kind or the junction model, for logs and troubleshooting
    pub fn model_name(&self, nr: LaneNr) -> &str {
        match self.junctions.get((nr.piece as usize).wrapping_sub(self.roads.len())) {
            Some(k) => &self.model_names[k.model as usize],
            None => self.kind_name(nr),
        }
    }

    fn lane_count(&self, piece: u32) -> usize {
        match self.roads.get(piece as usize) {
            Some(s) => self.kinds[s.kind as usize].lanes.len(),
            None => self.models[self.junctions[piece as usize - self.roads.len()].model as usize].len(),
        }
    }

    /// Lanes in the driving direction of the given lane
    pub fn lanes_same_direction(&self, nr: LaneNr) -> usize {
        self.as_road(nr).map_or(0, |s| {
            let a = &self.kinds[s.kind as usize].lanes;
            a.iter().filter(|x| x.forwards == a[nr.under as usize].forwards).count()
        })
    }

    pub fn bend(&self, nr: LaneNr) -> Bend {
        let world_pos = |p: [i32; 3]| [p[0] as f64 / 256.0, p[1] as f64 / 256.0, p[2] as f64 / 256.0];
        if let Some(s) = self.roads.get(nr.piece as usize) {
            let (here, before) = (&self.kinds[s.kind as usize].lanes, &self.kinds[s.previous as usize].lanes);
            let l = here[nr.under as usize];
            let same = here.len() == before.len() && here.iter().zip(before).all(|(a, b)| a.forwards == b.forwards);
            return Bend {
                right_at_start: if same { before[nr.under as usize].right - l.right } else { 0.0 },
                p0: world_pos(s.p[0]),
                d0: s.d[0].map(f64::from),
                p1: world_pos(s.p[1]),
                d1: s.d[1].map(f64::from),
                length: s.length as f64,
                right: l.right,
                backwards: l.forwards == s.left,
            };
        }
        let k = &self.junctions[nr.piece as usize - self.roads.len()];
        let f = &self.models[k.model as usize][nr.under as usize];
        let (c, s, o) = (k.cos as f64, k.sin as f64, world_pos(k.p));
        let spin = |v: [f64; 3]| [v[0] * c - v[2] * s, v[1], v[0] * s + v[2] * c];
        let pos = |p: [f32; 3]| {
            let v = spin([0, 1, 2].map(|i| (p[i] - k.origin[i]) as f64));
            [o[0] + v[0], o[1] + v[1], o[2] + v[2]]
        };
        Bend {
            p0: pos(f.p[0]),
            d0: spin(f.d[0].map(f64::from)),
            p1: pos(f.p[1]),
            d1: spin(f.d[1].map(f64::from)),
            length: f.length as f64,
            right: 0.0,
            right_at_start: 0.0,
            backwards: false,
        }
    }

    fn grid_cell(p: &Point) -> (i32, i32) {
        ((p.x / GRID).floor() as i32, (p.z / GRID).floor() as i32)
    }

    /// Rotates a place on the map into the coordinates of the junction model. This way the often hundreds
    /// of lines do not have to be rotated into the world one by one.
    fn in_model(k: &Junction, p: &Point) -> (f32, f32) {
        let (c, s) = (k.cos as f64, k.sin as f64);
        let (x, z) = (p.x - k.p[0] as f64 / 256.0, p.z - k.p[2] as f64 / 256.0);
        ((x * c + z * s) as f32 + k.origin[0], (z * c - x * s) as f32 + k.origin[2])
    }

    /// All lanes on which a vehicle could drive at this place with this heading
    pub fn search(&self, p: &Point, heading: f64, far: f64, oblique: f64) -> Vec<Hit> {
        let mut out: Vec<Hit> = Vec::new();
        let mut check = |nr: LaneNr| {
            let b = self.bend(nr);
            let (t, distance) = b.nearest(p);
            let (q, w) = b.point_at(t);
            let heading_error = norm(heading - w);
            if distance <= far && heading_error.abs() <= oblique && (q.y - p.y).abs() < 4.0 {
                out.push(Hit { nr, t, distance, heading_error });
            }
        };
        // For a point at most `far` beside a line, the ways to both ends together are hardly longer than
        // the line
        for &piece in self.fields.get(&Self::grid_cell(p)).into_iter().flatten() {
            if let Some(k) = self.junctions.get((piece as usize).wrapping_sub(self.roads.len())) {
                let (x, z) = Self::in_model(k, p);
                for (under, l) in self.models[k.model as usize].iter().enumerate() {
                    let way: f32 = l.p.iter().map(|e| (e[0] - x).hypot(e[2] - z)).sum();
                    if way <= l.length * 1.05 + 2.0 * far as f32 + 0.5 {
                        check(LaneNr { piece, under: under as u16 });
                    }
                }
            } else {
                let s = &self.roads[piece as usize];
                let way: f64 =
                    s.p.iter().map(|e| (e[0] as f64 / 256.0 - p.x).hypot(e[2] as f64 / 256.0 - p.z)).sum();
                if way <= s.length as f64 * 1.05 + 80.0 {
                    (0..self.lane_count(piece) as u16).for_each(|under| check(LaneNr { piece, under }));
                }
            }
        }
        out.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        out
    }
    /// Lanes that begin where another one ends
    pub fn connection(&self, end: &Point, heading: f64, far: f64) -> Vec<(LaneNr, f64)> {
        let mut out: Vec<(LaneNr, f64)> = Vec::new();
        let mut check = |nr: LaneNr| {
            let (p, w) = self.bend(nr).point_at(0.0);
            let d = p.distance(end);
            if d <= far && norm(w - heading).abs() < 0.17 && (p.y - end.y).abs() < 2.5 {
                out.push((nr, d));
            }
        };
        for &piece in self.fields.get(&Self::grid_cell(end)).into_iter().flatten() {
            let Some(k) = self.junctions.get((piece as usize).wrapping_sub(self.roads.len())) else {
                // Roads can only connect at their two ends; none is wider than 40 m
                let s = &self.roads[piece as usize];
                let nearby = |p: &[i32; 3]| {
                    (p[0] as f64 / 256.0 - end.x).abs() < 40.0 && (p[2] as f64 / 256.0 - end.z).abs() < 40.0
                };
                if s.p.iter().any(nearby) {
                    (0..self.lane_count(piece) as u16).for_each(|under| check(LaneNr { piece, under }));
                }
                continue;
            };
            let (x, z) = Self::in_model(k, end);
            let far = far as f32 + 0.05;
            for (under, l) in self.models[k.model as usize].iter().enumerate() {
                if (l.p[0][0] - x).abs() <= far && (l.p[0][2] - z).abs() <= far {
                    check(LaneNr { piece, under: under as u16 });
                }
            }
        }
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }
    fn fill_grid(&mut self) {
        let mut fields: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for piece in 0..(self.roads.len() + self.junctions.len()) as u32 {
            let (mut a, mut b) = ([f64::MAX; 2], [f64::MIN; 2]);
            for under in 0..self.lane_count(piece) as u16 {
                let bend = self.bend(LaneNr { piece, under });
                for i in 0..=8 {
                    let p = bend.point_at(i as f64 / 8.0).0;
                    a = [a[0].min(p.x), a[1].min(p.z)];
                    b = [b[0].max(p.x), b[1].max(p.z)];
                }
            }
            if a[0] > b[0] {
                continue;
            }
            let down = Self::grid_cell(&Point { x: a[0] - 8.0, y: 0.0, z: a[1] - 8.0 });
            let top = Self::grid_cell(&Point { x: b[0] + 8.0, y: 0.0, z: b[1] + 8.0 });
            if top.0 - down.0 > MAX_CELLS || top.1 - down.1 > MAX_CELLS {
                continue; // broken entry
            }
            for i in down.0..=top.0 {
                for j in down.1..=top.1 {
                    fields.entry((i, j)).or_default().push(piece);
                }
            }
        }
        fields.values_mut().for_each(|v| v.shrink_to_fit());
        self.fields = fields;
    }
}

// ---------- Definition files ----------

/// Splits an SII file into (kind, name, content)
fn blocks(text: &str) -> Vec<(String, String, String)> {
    let clean: String = text
        .lines()
        .map(|z| z.split('#').next().unwrap_or("").split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = Vec::new();
    let mut rest = clean.as_str();
    while let Some(opening) = rest.find('{') {
        let header = &rest[..opening];
        let inside = &rest[opening + 1..];
        if let Some((kind, name)) = header.trim_end().rsplit('\n').next().unwrap_or("").split_once(':') {
            if let Some(closing) = inside.find('}') {
                out.push((kind.trim().to_string(), name.trim().to_string(), inside[..closing].to_string()));
                rest = &inside[closing + 1..];
                continue;
            }
        }
        rest = inside;
    }
    out
}

fn fields<'a>(content: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    content.lines().filter_map(move |z| {
        let (k, v) = z.split_once(':')?;
        let k = k.trim().split('[').next()?;
        (k == name).then(|| v.trim())
    })
}

fn number(s: &str) -> Option<f64> {
    s.trim().parse().ok()
}

fn with_includes(game: &Game, text: String) -> String {
    let mut out = text.clone();
    for z in text.lines().filter(|z| z.trim_start().starts_with("@include")) {
        if let Some(t) = z.split('"').nth(1).and_then(|n| {
            let n = if n.starts_with('/') { n.to_string() } else { format!("def/world/{n}") };
            game.text(&n)
        }) {
            out.push('\n');
            out.push_str(&t);
        }
    }
    out
}

/// Only lanes on which a truck can drive. Rails and blocked areas keep their slot but do not count.
fn drivable(kind: &str) -> bool {
    !kind.starts_with("traffic_lane.rail") && !kind.starts_with("traffic_lane.no_vehicles")
}

fn road_kind(content: &str) -> RoadKind {
    let list = |n: &str| fields(content, n).map(str::to_string).collect::<Vec<_>>();
    let offset = |n: &str| {
        fields(content, n)
            .map(|v| v.trim_start_matches('(').split(',').next().and_then(number).unwrap_or(0.0))
            .collect::<Vec<_>>()
    };
    let (right, left) = (list("lanes_right"), list("lanes_left"));
    let (vr, vl) = (offset("lane_offsets_right"), offset("lane_offsets_left"));
    let middle = fields(content, "road_offset").next().and_then(number).unwrap_or(0.0);
    let mut lanes = Vec::new();
    // On one-way roads the road line is in the middle; with an odd number there is one more lane to the
    // left of it.
    let both = !right.is_empty() && !left.is_empty();
    for (names, dx, side) in [(&right, &vr, 1.0), (&left, &vl, -1.0)] {
        let beginning = if both { 0.0 } else { -LANE_WIDTH * names.len().div_ceil(2) as f64 };
        for (i, kind) in names.iter().enumerate() {
            let x = beginning + LANE_WIDTH * (i as f64 + 0.5) + dx.get(i).copied().unwrap_or(0.0) + middle;
            if drivable(kind) {
                lanes.push(LanePosition { right: side * x, forwards: side > 0.0 });
            }
        }
    }
    let name = fields(content, "name").next().unwrap_or("").trim_matches('"').to_string();
    RoadKind { name, lanes }
}

// ---------- Binary files ----------

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u32(&self, i: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.0.get(i..i + 4)?.try_into().ok()?))
    }
    fn u64(&self, i: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.0.get(i..i + 8)?.try_into().ok()?))
    }
    fn f32(&self, i: usize) -> Option<f32> {
        self.u32(i).map(f32::from_bits)
    }
    fn three(&self, i: usize) -> Option<[f32; 3]> {
        Some([self.f32(i)?, self.f32(i + 4)?, self.f32(i + 8)?])
    }
    /// Forward direction (-Z) of a rotation, stored as w, x, y, z
    fn heading(&self, i: usize) -> Option<[f32; 3]> {
        let (w, x, y, z) = (self.f32(i)?, self.f32(i + 4)?, self.f32(i + 8)?, self.f32(i + 12)?);
        Some([-2.0 * (x * z + w * y), -2.0 * (y * z - w * x), -(1.0 - 2.0 * (x * x + y * y))])
    }
}

fn token(mut v: u64) -> String {
    const LETTERS: &[u8; 38] = b"\x000123456789abcdefghijklmnopqrstuvwxyz_";
    let mut s = String::new();
    while v > 0 {
        s.push(LETTERS[(v % 38) as usize] as char);
        v /= 38;
    }
    s
}

struct Model {
    node: Vec<([f32; 3], [f32; 3])>,
    line_list: Vec<DriveLine>,
}

fn model(b: &[u8]) -> Option<Model> {
    let l = Reader(b);
    if l.u32(0)? != 25 {
        return None; // unknown version: better no lane than a wrong one
    }
    let (nk, nl) = (l.u32(4)? as usize, l.u32(8)? as usize);
    let (ok, ol) = (l.u32(48)? as usize, l.u32(52)? as usize);
    if nk > 200 || nl > 5000 {
        return None;
    }
    let node = (0..nk).map(|i| Some((l.three(ok + 104 * i + 16)?, l.three(ok + 104 * i + 28)?))).collect::<Option<_>>()?;
    let line_list = (0..nl)
        .map(|i| {
            let o = ol + 132 * i;
            Some(DriveLine {
                p: [l.three(o + 16)?, l.three(o + 28)?],
                d: [l.heading(o + 40)?, l.heading(o + 56)?],
                length: l.f32(o + 72)?,
            })
        })
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .filter(|f| f.length.is_finite() && f.length > 0.05 && f.length < 2000.0)
        .collect();
    Some(Model { node, line_list })
}

struct Node {
    p: [i32; 3],
    d: [f32; 3],
}

#[derive(Default)]
struct Sector {
    roads: Vec<(u64, u32, u64, u64, f32)>, // Kind, flags, beginning, end, length
    junctions: Vec<(u64, Vec<u64>, usize)>,  // Model, nodes, origin
    node: Vec<(u64, Node)>,
}

fn sector(b: &[u8]) -> Option<Sector> {
    let l = Reader(b);
    let n = b.len();
    if n < 40 {
        return None;
    }
    // The node table is at the end: count, 56 bytes each, then a list of 8-byte identifiers up to the end
    // of the file.
    let mut table: Option<(usize, usize)> = None;
    for at in 16..n - 8 {
        let k = l.u32(at)? as usize;
        let end = at + 4 + 56 * k;
        if k == 0 || end + 4 > n || end + 4 + 8 * l.u32(end)? as usize != n {
            continue;
        }
        let clean = (0..k).all(|i| {
            let o = at + 4 + 56 * i + 20;
            ((0..4).map(|j| l.f32(o + 4 * j).unwrap_or(9.0).powi(2)).sum::<f32>() - 1.0).abs() < 0.01
        });
        if clean && table.is_none_or(|t| k > t.1) {
            table = Some((at, k));
        }
    }
    let (limit, count) = table?;
    let mut s = Sector::default();
    let mut forward: HashMap<u64, u64> = HashMap::new();
    let mut backward: HashMap<u64, u64> = HashMap::new();
    for i in 0..count {
        let o = limit + 4 + 56 * i;
        let uid = l.u64(o)?;
        let p = [l.u32(o + 8)? as i32, l.u32(o + 12)? as i32, l.u32(o + 16)? as i32];
        s.node.push((uid, Node { p, d: l.heading(o + 20)? }));
        for (grid_cell, road_map) in [(36, &mut backward), (44, &mut forward)] {
            let goal = l.u64(o + grid_cell)?;
            if goal != 0 {
                road_map.insert(goal, uid);
            }
        }
    }
    let known: HashSet<u64> = forward.keys().chain(backward.keys()).copied().collect();
    let mut p = 16;
    while p + HEADER < limit {
        let kind = b[p];
        if (kind != 3 && kind != 4) || l.u32(p)? != kind as u32 {
            p += 1;
            continue;
        }
        let uid = l.u64(p + 4)?;
        let o = p + HEADER;
        p += 1;
        if !known.contains(&uid) {
            continue;
        }
        if kind == 3 {
            let (Some(a), Some(e), Some(length)) = (l.u64(o + 197), l.u64(o + 205), l.f32(o + 213)) else { continue };
            let fits = forward.get(&uid).is_none_or(|&k| k == a) && backward.get(&uid).is_none_or(|&k| k == e);
            if fits && length > 0.1 && length < 5000.0 {
                s.roads.push((l.u64(o + 9)?, l.u32(o)?, a, e, length));
            }
        } else {
            let mut close_junction = || {
                let m = l.u64(o + 5)?;
                let parts = l.u32(o + 21)? as usize;
                let mut q = o + 25 + 8 * (parts < 500).then_some(parts)?;
                let nk = l.u32(q)? as usize;
                (1..60).contains(&nk).then_some(())?;
                let node = (0..nk).map(|i| l.u64(q + 4 + 8 * i)).collect::<Option<Vec<_>>>()?;
                q += 4 + 8 * nk;
                let na = l.u32(q)? as usize;
                q += 4 + 8 * (na < 1000).then_some(na)?;
                let origin = (l.u32(q + 8)? & 0xffff) as usize;
                (origin < nk).then_some(())?;
                s.junctions.push((m, node, origin));
                Some(())
            };
            close_junction();
        }
    }
    Some(s)
}

/// Reads the whole map of Europe. Takes a few seconds depending on the PC, so call it in the background.
pub fn load_map(game: &Game, workers: usize) -> Result<RoadNet, String> {
    let mut net = RoadNet::default();
    // Road kinds
    let mut kinds: HashMap<String, u16> = HashMap::new();
    let mut junction_route: HashMap<String, String> = HashMap::new();
    let mut seen = HashSet::new();
    for (i, name) in game.folder("def/world") {
        let is_road = name.starts_with("road_look.");
        if !is_road && !(name.starts_with("prefab.") && name.ends_with(".sii")) || !seen.insert((i, name.clone())) {
            continue;
        }
        let Some((false, b)) = game.archives[i].fetch(crate::archive::city(format!("def/world/{name}").as_bytes())) else {
            continue;
        };
        let text = with_includes(game, String::from_utf8_lossy(&b).into_owned());
        for (kind, name, content) in blocks(&text) {
            if kind == "road_look" {
                let Some(short) = name.strip_prefix("road.") else { continue };
                let new = road_kind(&content);
                match kinds.get(short) {
                    Some(&i) => net.kinds[i as usize] = new,
                    None => {
                        kinds.insert(short.to_string(), net.kinds.len() as u16);
                        net.kinds.push(new);
                    }
                }
            } else if kind == "prefab_model" {
                let route = fields(&content, "prefab_desc").next().unwrap_or("").trim_matches('"').to_string();
                if let Some(short) = name.strip_prefix("prefab.") {
                    junction_route.insert(short.to_string(), route);
                }
            }
        }
    }
    if net.kinds.is_empty() {
        return Err("no road kinds found".into());
    }

    // Sectors, spread over several threads
    let mut names: HashMap<String, usize> = HashMap::new();
    for (i, n) in game.folder("map/europe") {
        if n.ends_with(".base") {
            names.insert(n, i);
        }
    }
    if names.is_empty() {
        return Err("no map sectors found".into());
    }
    let mut list: Vec<(String, usize)> = names.into_iter().collect();
    list.sort(); // fixed order, so that test runs are repeatable
    let workers = workers.max(1);
    let parts: Vec<(Vec<Sector>, usize)> = std::thread::scope(|s| {
        let interventions: Vec<_> = (0..workers)
            .map(|f| {
                let list = &list;
                s.spawn(move || {
                    let mut out = Vec::new();
                    let mut bad = 0;
                    for (name, i) in list.iter().skip(f).step_by(workers) {
                        let h = crate::archive::city(format!("map/europe/{name}").as_bytes());
                        match game.archives[*i].fetch(h) {
                            Some((_, b)) if b.len() < 100 => {}
                            Some((_, b)) => match sector(&b) {
                                Some(x) => out.push(x),
                                None => bad += 1,
                            },
                            None => bad += 1,
                        }
                    }
                    (out, bad)
                })
            })
            .collect();
        interventions.into_iter().map(|g| g.join().unwrap_or_default()).collect()
    });
    let bad: usize = parts.iter().map(|t| t.1).sum();
    let mut node: HashMap<u64, Node> = HashMap::new();
    let mut roads = Vec::new();
    let mut junctions = Vec::new();
    for s in parts.into_iter().flat_map(|t| t.0) {
        node.extend(s.node);
        roads.extend(s.roads);
        junctions.extend(s.junctions);
    }

    let mut without = 0;
    let ended: HashMap<u64, u16> =
        roads.iter().filter_map(|s| Some((s.3, *kinds.get(&token(s.0))?))).collect();
    for (kind, flags, beginning, e, length) in roads {
        let a = beginning;
        let (Some(&kind), Some(a), Some(e)) = (kinds.get(&token(kind)), node.get(&a), node.get(&e)) else {
            without += 1;
            continue;
        };
        if !net.kinds[kind as usize].lanes.is_empty() {
            let previous = ended.get(&beginning).copied().unwrap_or(kind);
            let left = flags & LEFT_HAND_TRAFFIC != 0;
            net.roads.push(Road { p: [a.p, e.p], d: [a.d, e.d], length, kind, previous, left });
        }
    }

    let mut models: HashMap<u64, Option<(u16, Vec<([f32; 3], [f32; 3])>)>> = HashMap::new();
    for (m, ks, origin) in junctions {
        let item = models.entry(m).or_insert_with(|| {
            let route = junction_route.get(&token(m))?;
            let m = model(&game.file(route)?)?;
            net.model_names.push(route.rsplit('/').next().unwrap_or("").to_string());
            net.models.push(m.line_list);
            Some(((net.models.len() - 1) as u16, m.node))
        });
        let (Some((nr, mk)), Some(k)) = (item, node.get(&ks[0])) else {
            without += 1;
            continue;
        };
        let Some(&(up, ud)) = mk.get(origin) else {
            without += 1;
            continue;
        };
        if net.models[*nr as usize].is_empty() {
            continue;
        }
        // Rotation around the vertical axis that puts the model node onto the map node
        let spin = (k.d[0] as f64).atan2(-k.d[2] as f64) - (ud[0] as f64).atan2(-ud[2] as f64);
        net.junctions.push(Junction {
            model: *nr,
            p: k.p,
            origin: up,
            cos: spin.cos() as f32,
            sin: spin.sin() as f32,
        });
    }
    if net.roads.len() < 1000 {
        return Err(format!("only {} roads read, the map format has probably changed", net.roads.len()));
    }
    net.fill_grid();
    net.report = format!(
        "{} road pieces, {} junctions, {} road kinds, {} sectors, {} unreadable, {} not assigned",
        net.roads.len(),
        net.junctions.len(),
        net.kinds.len(),
        list.len(),
        bad,
        without
    );
    Ok(net)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(text: &str) -> Vec<(f64, bool)> {
        road_kind(text).lanes.iter().map(|s| (s.right, s.forwards)).collect()
    }

    #[test]
    fn lanes_in_cross_section() {
        assert_eq!(
            kind("lanes_right[]: traffic_lane.road.local\nlanes_left[]: traffic_lane.road.local"),
            [(2.25, true), (-2.25, false)]
        );
        assert_eq!(kind("lanes_right[]: traffic_lane.road.motorway"), [(-2.25, true)]);
        let three = "lanes_right[]: traffic_lane.road.motorway\n".repeat(3);
        assert_eq!(kind(&three), [(-6.75, true), (-2.25, true), (2.25, true)]);
        // A rail takes up a slot but is not a lane
        assert_eq!(
            kind("road_offset: 2.0\nlanes_right[]: traffic_lane.rail.tram\nlanes_right[]: traffic_lane.road.local\nlanes_left[]: traffic_lane.road.local"),
            [(8.75, true), (-4.25, false)]
        );
    }

    #[test]
    fn straight_bend_with_offset() {
        let b = Bend {
            p0: [0.0; 3],
            d0: [0.0, 0.0, -1.0],
            p1: [0.0, 0.0, -100.0],
            d1: [0.0, 0.0, -1.0],
            length: 100.0,
            right: 2.25,
            right_at_start: 0.0,
            backwards: false,
        };
        let (p, w) = b.point_at(0.5);
        assert!((p.x - 2.25).abs() < 1e-9 && (p.z + 50.0).abs() < 1e-9 && w.abs() < 1e-9);
        let (t, d) = b.nearest(&Point { x: 3.0, y: 0.0, z: -25.0 });
        assert!((t - 0.25).abs() < 1e-3 && (d - 0.75).abs() < 1e-3);
        // Wider central reservation before it: 3 m further right at the beginning, normal at the end
        let u = Bend { right_at_start: 3.0, ..b };
        assert!((u.point_at(0.0).0.x - 5.25).abs() < 1e-9 && (u.point_at(0.5).0.x - 3.75).abs() < 1e-9 && (u.point_at(1.0).0.x - 2.25).abs() < 1e-9);
        assert!(u.point_at(0.5).1 > 0.04 && u.point_at(0.0).1.abs() < 1e-9);
        let r = Bend { backwards: true, right: -2.25, ..b };
        let (p, w) = r.point_at(0.0);
        assert!((p.x + 2.25).abs() < 1e-9 && (p.z + 100.0).abs() < 1e-9 && (w.abs() - PI).abs() < 1e-9);
    }
}
