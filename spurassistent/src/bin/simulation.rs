//! Tests the assistant without the game: a simulated truck with trailer drives on the real roads from the
//! map files.
//!
//! Usage: simulation <game folder> <output folder> [number of random trips]

use spurassistent::archive::Game;
use spurassistent::vehicle::{Drive, Truck, Rng, Wheel, DT};
use spurassistent::road_map::{load_map, norm, RoadNet, Point, LaneNr};
use spurassistent::controller::{Assistant, Settings, Event, Reason, State};
use spurassistent::lane::{Route, RouteEnd};
use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

const NOTICEABLE: f64 = 2.0 / 450.0;

/// Distance of a point to the real, unsmoothed lane centre from the map, left is positive
fn deviation(net: &RoadNet, nr: LaneNr, p: &Point) -> Option<f64> {
    let b = net.bend(nr);
    let (t, d) = b.nearest(p);
    if t <= 0.0 || t >= 1.0 {
        return None;
    }
    let (q, w) = b.point_at(t);
    let left = -(p.x - q.x) * w.cos() + (p.z - q.z) * w.sin();
    Some(d.copysign(left))
}

#[derive(Default, Clone)]
struct Samples(Vec<f64>);

impl Samples {
    fn share(&mut self, p: f64) -> f64 {
        if self.0.is_empty() {
            return f64::NAN;
        }
        self.0.sort_by(f64::total_cmp);
        self.0[((self.0.len() - 1) as f64 * p) as usize]
    }
}

struct ResultCode {
    metres: f64,
    middle: Samples,
    tail: Samples,
    lateral_jerk: Samples,
    /// Zero crossings of the steering movement per minute, a measure of oscillation
    oscillation: f64,
    end: Option<Reason>,
    early_warning: f64,
    course: String,
}

/// What could be different in the real game than expected
#[derive(Clone, Copy, PartialEq)]
enum Disturbance {
    Nothing,
    /// The force feedback turns the released steering wheel along by this share
    WheelDrifts(f64),
    /// The game reads the input irregularly, on average only in this share of the telemetry frames.
    /// According to the SDK the telemetry comes with every physics step, the input is read with every drawn
    /// frame.
    ReadRate(f64),
    /// The game does not accept the steering of the assistant at all
    SteeringIgnored,
}

struct Plan {
    disturbance: Disturbance,
    wheel: Wheel,
    dt: f64,
    truck: Truck,
    config: Settings,
    highest: f64,
    lateral_limit: f64,
    offset: f64,
    oblique: f64,
    reach: f64,
    logger: bool,
    loud: bool,
}

impl Plan {
    fn new(highest_kmh: f64, reach: f64) -> Self {
        Plan {
            disturbance: Disturbance::Nothing,
            wheel: Wheel::G923,
            dt: DT,
            truck: Truck::normal(),
            config: Settings::default(),
            highest: highest_kmh / 3.6,
            lateral_limit: 2.0,
            offset: 0.0,
            oblique: 0.0,
            reach,
            logger: false,
            loud: false,
        }
    }
}

/// Starts in the middle of the given lane and drives until the assistant hands over or the route is
/// completed.
fn drive(net: &RoadNet, start: LaneNr, ab: f64, plan: &Plan, z: &mut Rng) -> Option<ResultCode> {
    let (p, w) = net.bend(start).point_at(ab);
    let (in_advance, k0) = {
        let mut q = Route::begin(net, &p, w)?;
        q.lengthen(net, &p, 150.0);
        let s = q.position(&p).s;
        (q.strongest_curvature(s, s + 60.0), q.curvature(s))
    };
    let v0 = plan.highest.min((plan.lateral_limit / in_advance.max(1e-5)).sqrt()).max(7.0);
    let lateral = Point { x: p.x - w.cos() * plan.offset, y: p.y, z: p.z + w.sin() * plan.offset };
    let mut f = Drive::new(plan.truck, lateral, norm(w + plan.oblique), v0);
    let dt = plan.dt;
    f.dt = dt;
    let mut a = Assistant::new(plan.config.clone());
    a.dims = plan.truck.dims;
    a.toggle();
    let mut e = ResultCode {
        metres: 0.0,
        middle: Samples::default(),
        tail: Samples::default(),
        lateral_jerk: Samples::default(),
        oscillation: 0.0,
        end: None,
        early_warning: 0.0,
        course: String::from("time_s,metres,kmh,x,z,deviation_centre_m,deviation_tail_m,steering,radius_m\n"),
    };
    let (mut steering, mut secs, mut steering_since) = (0.0, 0.0, 0.0);
    // This is how the person steers when switching on: matching the bend they are in right now
    let mut hand = f.settled(k0);
    let (mut old_yaw, mut sign, mut changes) = (0.0, 0.0f64, 0);
    let mut reversals: f64 = 0.0;
    let mut warned_at = None;
    let mut brake = 0.0;
    let mut feedback: VecDeque<f64> = VecDeque::new();
    // What the game currently knows as the steering of the assistant
    let (mut applied, mut phase) = (0.0, 0.0);
    let mut lanes: VecDeque<LaneNr> = VecDeque::new();
    while e.metres < plan.reach && secs < 1200.0 {
        // The person holds the bend until the assistant takes over, and then lets go of the steering wheel
        if steering_since > 0.3 && !(matches!(plan.disturbance, Disturbance::WheelDrifts(_)) && steering_since > 1.5) {
            hand = plan.wheel.turn(hand, f.steering, f.speed, dt);
        }
        if let (Disturbance::WheelDrifts(part), true) = (plan.disturbance, steering_since > 1.5) {
            hand += (part * steering - hand) * (dt / 0.8);
        }
        // The feedback also arrives a few frames later
        feedback.push_back(applied);
        let reported = if feedback.len() > plan.truck.delay { feedback.pop_front().unwrap() } else { 0.0 };
        let mut m = f.measurement(reported + hand, z);
        m.brake = brake;
        let out = a.step(&m, net);
        steering = out.steering;
        match plan.disturbance {
            Disturbance::SteeringIgnored => {}
            Disturbance::ReadRate(part) => {
                phase += part * z.between(0.5, 1.5);
                if phase >= 1.0 {
                    phase -= 1.0;
                    applied = steering;
                }
            }
            _ => applied = steering,
        }
        if plan.loud && (secs / dt).round() as u64 % 15 == 0 || plan.loud && out.event.is_some() {
            let l = out.position.unwrap_or_default();
            let k = a.route().map_or(0.0, |p| p.curvature(l.s));
            println!("{secs:6.2} {:5.1}km/h left {:6.2} skewed {:6.3} rest {:5.0} k {:8.5} u {:7.4} learned {:.2?} person {:.3} {:?} {}", f.speed * 3.6, l.left, norm(m.heading - l.heading), l.rest, k, steering, a.learned(), a.person(), out.event, a.route().map_or("", |p| net.kind_name(p.lane())));
        }
        match out.event {
            Some(Event::EarlyWarning(_)) => warned_at = Some(secs),
            Some(Event::HandedOver(g) | Event::SwitchedOff(g)) => {
                e.end = Some(g);
                e.early_warning = warned_at.map_or(0.0, |w| secs - w);
                break;
            }
            _ => {}
        }
        // The driver only controls the speed, mostly without the brake pedal. If that is not enough before
        // a tight bend, they brake.
        let mut target = plan.highest;
        let mut radius = f64::INFINITY;
        if let (Some(route), Some(l)) = (a.route(), out.position) {
            for i in 0..12 {
                let way = i as f64 * 10.0;
                let k = route.strongest_curvature(l.s + way, l.s + way + 10.0).max(1e-6);
                target = target.min(((plan.lateral_limit / k) + 2.0 * 1.0 * way).sqrt());
            }
            radius = 1.0 / route.curvature(l.s).abs().max(1e-6);
            let nr = route.lane();
            if lanes.back() != Some(&nr) {
                lanes.push_back(nr);
                if lanes.len() > 6 {
                    lanes.pop_front();
                }
            }
        }
        brake = if f.speed > target + 4.0 { 0.3 } else { 0.0 };
        f.step(applied + hand, (target - f.speed).clamp(-1.0, 0.5));
        // The height follows the road
        if let Some((nr, _)) = lanes.back().map(|&n| (n, ())) {
            let b = net.bend(nr);
            f.pos.y = b.point_at(b.nearest(&f.pos).0).0.y;
        }
        secs += dt;
        if out.state == State::Steers {
            e.metres += f.speed * dt;
            steering_since += dt;
        } else if secs > 5.0 {
            return None; // it could not even be switched on there
        }
        // Settling after switching on does not count as deviation, unless it was centred
        if steering_since > if plan.offset == 0.0 && plan.oblique == 0.0 { 1.5 } else { 6.0 } {
            let middle = f.place((f.truck.dims.front_axle + f.truck.dims.rear_axle) * 0.5);
            // More than 5 m away means: this piece belongs to another place on the route
            let closest = |p: &Point| {
                lanes
                    .iter()
                    .filter_map(|&n| deviation(net, n, p))
                    .filter(|d| d.abs() < 5.0)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()))
            };
            let dm = closest(&middle);
            let dh = f.tail().and_then(|h| closest(&h));
            if let Some(d) = dm {
                e.middle.0.push(d.abs());
            }
            if let Some(d) = dh {
                e.tail.0.push(d.abs());
            }
            e.lateral_jerk.0.push(((f.yaw - old_yaw) * f.speed / dt).abs());
            // Oscillation: turning points of the steering with at least 2 degrees of steering wheel
            // rotation between them (900 degree wheel)
            if (steering - reversals) * sign > 0.0 || sign == 0.0 {
                if sign == 0.0 && (steering - reversals).abs() > NOTICEABLE {
                    sign = (steering - reversals).signum();
                }
                if sign != 0.0 {
                    reversals = steering;
                }
            } else if (steering - reversals).abs() > NOTICEABLE {
                changes += 1;
                sign = -sign;
                reversals = steering;
            }
            if plan.logger && (secs / dt).round() as u64 % 6 == 0 {
                let _ = writeln!(
                    e.course,
                    "{:.2},{:.1},{:.1},{:.2},{:.2},{:.3},{:.3},{:.4},{:.0}",
                    secs,
                    e.metres,
                    f.speed * 3.6,
                    middle.x,
                    middle.z,
                    dm.unwrap_or(f64::NAN),
                    dh.unwrap_or(f64::NAN),
                    steering,
                    radius.min(99999.0)
                );
            }
        }
        old_yaw = f.yaw;
    }
    e.oscillation = changes as f64 / (steering_since / 60.0).max(0.05);
    Some(e)
}

struct Attributes {
    radius: f64,
    length: f64,
    end: RouteEnd,
}

fn attributes(net: &RoadNet, nr: LaneNr, reach: f64) -> Option<Attributes> {
    let (p, w) = net.bend(nr).point_at(0.5);
    let mut route = Route::begin(net, &p, w)?;
    route.lengthen(net, &p, reach);
    let l = route.position(&p);
    let k = route.strongest_curvature(l.s, l.s + l.rest.min(reach));
    Some(Attributes { radius: 1.0 / k.max(1e-6), length: l.rest, end: route.end })
}

fn random_lane(net: &RoadNet, z: &mut Rng, fits: &dyn Fn(&str, usize) -> bool) -> LaneNr {
    loop {
        let piece = (z.next_ones() * net.roads.len() as f64) as u32;
        let kind = &net.kinds[net.roads[piece as usize].kind as usize];
        let under = (z.next_ones() * kind.lanes.len() as f64) as u16;
        let nr = LaneNr { piece, under };
        if fits(&kind.name, net.lanes_same_direction(nr)) {
            return nr;
        }
    }
}

fn motorway(name: &str, lanes: usize) -> bool {
    (name.contains(" hw ") || name.contains("highway") || name.contains("motorway")) && lanes >= 2 && !name.contains("exit")
}

fn country_road(name: &str, lanes: usize) -> bool {
    lanes == 1 && (name.contains("road 1") || name.contains("1-1")) && !name.contains("one way") && !name.contains("invis")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let game_folder = args.get(1).expect("the game folder is missing");
    let output = Path::new(args.get(2).expect("the output folder is missing"));
    let number: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(400);
    std::fs::create_dir_all(output).expect("create the output folder");

    let t = Instant::now();
    let game = Game::open(Path::new(game_folder)).expect("open the game archives");
    let net = load_map(&game, 4).expect("read the map");
    println!("Map: {} ({:.1} s)", net.report, t.elapsed().as_secs_f64());
    let mut z = Rng(0x5eed_1234_abcd_0001);
    let mut report = String::from(
        "| Route | Metres | km/h | Tightest radius | Centre typical | Centre 99 % | Centre largest | Trailer 99 % | Oscillation/min | End |\n|---|---|---|---|---|---|---|---|---|---|\n",
    );

    // Selected routes
    type Choice<'a> = (&'a str, &'a str, f64, f64, &'a dyn Fn(&str, usize) -> bool, &'a dyn Fn(&Attributes) -> bool);
    let stretches: [Choice; 6] = [
        ("Straight motorway", "motorway_straight", 85.0, 1500.0, &motorway, &|m| m.radius > 4000.0 && m.length > 800.0),
        ("Motorway bend", "motorway_bend", 85.0, 1500.0, &motorway, &|m| (250.0..600.0).contains(&m.radius) && m.length > 500.0),
        ("Winding country road", "country_road", 70.0, 1500.0, &country_road, &|m| (90.0..180.0).contains(&m.radius) && m.length > 500.0),
        ("Narrow country road", "country_road_tight", 60.0, 900.0, &country_road, &|m| (28.0..50.0).contains(&m.radius) && m.length > 400.0),
        ("Hairpins", "hairpins", 50.0, 700.0, &country_road, &|m| (14.0..24.0).contains(&m.radius) && m.length > 300.0),
        ("Junction (hands over)", "junction", 60.0, 1500.0, &country_road, &|m| m.end == RouteEnd::Junction && (120.0..350.0).contains(&m.length)),
    ];
    for (name, file, kmh, reach, kind, form) in stretches {
        let mut found = 0;
        for _ in 0..400_000 {
            let nr = random_lane(&net, &mut z, kind);
            let Some(m) = attributes(&net, nr, 800.0) else { continue };
            if !form(&m) {
                continue;
            }
            let mut plan = Plan::new(kmh, reach);
            plan.logger = true;
            let Some(mut e) = drive(&net, nr, 0.5, &plan, &mut z) else { continue };
            if e.metres < 100.0 || (e.metres < reach * 0.6 && file != "junction") {
                continue;
            }
            found += 1;
            let _ = writeln!(
                report,
                "| {name} {found} ({}) | {:.0} | {kmh:.0} | {:.0} m | {:.2} m | {:.2} m | {:.2} m | {:.2} m | {:.1} | {} |",
                net.kind_name(nr),
                e.metres,
                m.radius,
                e.middle.share(0.5),
                e.middle.share(0.99),
                e.middle.share(1.0),
                e.tail.share(0.99),
                e.oscillation,
                e.end.map_or("driven to the end".into(), |g| format!("{} (warning {:.1} s before)", g.text(), e.early_warning)),
            );
            std::fs::write(output.join(format!("{file}_{found}.csv")), &e.course).expect("write the CSV");
            if found == 3 {
                break;
            }
        }
        if found == 0 {
            let _ = writeln!(report, "| {name} | no suitable route found | | | | | | | | |");
        }
    }

    let mut loud: usize = args.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    // Many random trips with random trucks, crosswind and a skewed start
    let _ = writeln!(report, "\n## Random trips\n");
    for (name, kind, kmh) in [
        ("Motorway", &motorway as &dyn Fn(&str, usize) -> bool, 88.0),
        ("Country road", &country_road, 70.0),
    ] {
        let (mut middle, mut tail, mut jerk, mut oscillation) = (Samples::default(), Samples::default(), Samples::default(), Samples::default());
        let (mut km, mut trips, mut skipped) = (0.0, 0, 0);
        let mut endings: BTreeMap<String, usize> = BTreeMap::new();
        let mut worst: Vec<(f64, String)> = Vec::new();
        let mut over = 0;
        while trips < number {
            let nr = random_lane(&net, &mut z, kind);
            let mut plan = Plan::new(kmh, 2500.0);
            plan.truck = Truck::random(&mut z);
            plan.wheel = Wheel { force: z.between(0.0, 1.4), rest: z.between(-0.02, 0.02) };
            plan.offset = z.between(-0.7, 0.7);
            plan.oblique = z.between(-0.03, 0.03);
            let seed = z.0;
            let Some(mut e) = drive(&net, nr, 0.5, &plan, &mut z) else {
                skipped += 1;
                if skipped > number * 20 {
                    break;
                }
                continue;
            };
            trips += 1;
            if (matches!(e.end, Some(Reason::LeftLane | Reason::Steer | Reason::SteeringHasNoEffect)) || e.middle.share(1.0) > 1.0) && loud > 0 {
                loud -= 1;
                println!("\n== {name} steer ratio {:.2} slip {:.4}/{:.4} delay {} lag {:.2} wheelbase {:.1}", plan.truck.steer_ratio, plan.truck.slip_front, plan.truck.slip_rear, plan.truck.delay, plan.truck.lag, plan.truck.dims.wheelbase());
                plan.loud = true;
                drive(&net, nr, 0.5, &plan, &mut Rng(seed));
            }
            km += e.metres / 1000.0;
            let largest = e.middle.share(1.0);
            if largest > 1.0 {
                over += 1;
            }
            let p = net.bend(nr).point_at(0.5).0;
            worst.push((if largest.is_nan() { 0.0 } else { largest }, format!("{} at {:.0}/{:.0}", net.kind_name(nr), p.x, p.z)));
            oscillation.0.push(e.oscillation);
            *endings.entry(e.end.map_or("route completed".into(), |g| g.text().to_string())).or_default() += 1;
            middle.0.append(&mut e.middle.0);
            tail.0.append(&mut e.tail.0);
            jerk.0.append(&mut e.lateral_jerk.0);
        }
        let _ = writeln!(
            report,
            "**{name}:** {trips} trips, {km:.0} km. Deviation of the tractor unit from the lane centre: typical {:.2} m, 95 % below {:.2} m, 99 % below {:.2} m, 99.9 % below {:.2} m, largest {:.2} m. \
             Trailer: 99 % below {:.2} m. Trips with more than 1 m of deviation: {over}. Lateral jerk 99 %: {:.1} m/s³. Steering changes per minute typical {:.1}, 95 % below {:.1}.\n",
            middle.share(0.5),
            middle.share(0.95),
            middle.share(0.99),
            middle.share(0.999),
            middle.share(1.0),
            tail.share(0.99),
            jerk.share(0.99),
            oscillation.share(0.5),
            oscillation.share(0.95),
        );
        for (g, n) in &endings {
            let _ = writeln!(report, "- {n} × {g}");
        }
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        let _ = writeln!(report, "- largest deviations: {}\n", worst.iter().take(6).map(|s| format!("{:.2} m {}", s.0, s.1)).collect::<Vec<_>>().join("; "));
    }

    // Disturbances
    let _ = writeln!(report, "## Disturbances\n\n{n} trips each on motorways and country roads.\n", n = number / 5);
    let _ = writeln!(report, "| Case | km | Centre 99 % | Centre largest | Steering changes/min | End |\n|---|---|---|---|---|---|");
    let cases: [(&str, Disturbance, f64, f64); 10] = [
        ("30 frames per second", Disturbance::Nothing, 1.0 / 30.0, 1.0),
        ("144 frames per second", Disturbance::Nothing, 1.0 / 144.0, 1.0),
        ("Input only at every 2nd physics step", Disturbance::ReadRate(0.5), DT, 1.0),
        ("Input only at every 4th physics step", Disturbance::ReadRate(0.25), DT, 1.0),
        ("Soft setting (0.7)", Disturbance::Nothing, DT, 0.7),
        ("Stiff setting (1.3)", Disturbance::Nothing, DT, 1.3),
        ("Steering wheel turns 30 % along", Disturbance::WheelDrifts(0.3), DT, 1.0),
        ("Steering wheel turns 30 % against", Disturbance::WheelDrifts(-0.3), DT, 1.0),
        ("Steering wheel turns along fully", Disturbance::WheelDrifts(1.0), DT, 1.0),
        ("Game ignores the steering", Disturbance::SteeringIgnored, DT, 1.0),
    ];
    for (name, disturbance, dt, stiffness) in cases {
        let (mut middle, mut oscillation, mut km) = (Samples::default(), Samples::default(), 0.0);
        let mut endings: BTreeMap<&str, usize> = BTreeMap::new();
        for (kind, kmh) in [(&motorway as &dyn Fn(&str, usize) -> bool, 88.0), (&country_road, 70.0)] {
            let (mut n, mut attempts) = (0, 0);
            while n < number / 5 && attempts < number * 20 {
                attempts += 1;
                let nr = random_lane(&net, &mut z, kind);
                let mut plan = Plan::new(kmh, 2000.0);
                plan.truck = Truck::random(&mut z);
                plan.wheel = Wheel { force: z.between(0.0, 1.4), rest: z.between(-0.02, 0.02) };
                (plan.disturbance, plan.dt, plan.config.stiffness) = (disturbance, dt, stiffness);
                let Some(mut e) = drive(&net, nr, 0.5, &plan, &mut z) else { continue };
                n += 1;
                km += e.metres / 1000.0;
                middle.0.append(&mut e.middle.0);
                oscillation.0.push(e.oscillation);
                *endings.entry(e.end.map_or("route completed", |g| g.text())).or_default() += 1;
            }
        }
        let endings: Vec<String> = endings.iter().map(|(g, n)| format!("{n} × {g}")).collect();
        let _ = writeln!(
            report,
            "| {name} | {km:.0} | {:.2} m | {:.2} m | {:.1} | {} |",
            middle.share(0.99),
            middle.share(1.0),
            oscillation.share(0.5),
            endings.join(", ")
        );
    }

    println!("{report}\nfinished after {:.0} s", t.elapsed().as_secs_f64());
    std::fs::write(output.join("simulation.md"), format!("# Simulation\n\nMap: {}\n\n{report}", net.report)).expect("write the report");
}
