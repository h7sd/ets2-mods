//! The actual assistant: decides when to steer and how much.
//!
//! Steering values count here as in the telemetry: -1 to 1, positive means left.

use crate::road_map::{norm, angle, RoadNet, Point};
use crate::lane::{Position, Route, RouteEnd};
use std::collections::VecDeque;

/// The game may need at most this many frames until a sent steering value arrives in the telemetry
const DELAY_MAX: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// 1.0 is normal, smaller steers softer, larger stiffer
    pub stiffness: f64,
    /// Metres to the right of the lane centre, negative is left
    pub offset: f64,
    /// Drive a little to the outside in bends, so that the trailer stays in the lane
    pub corner_compensation: bool,
    /// Take over again by itself after indicating, braking or own steering
    pub auto_resume: bool,
    pub from_kmh: f64,
    /// 1.0 is normal, larger needs more force on the steering wheel to take over from the assistant
    pub takeover: f64,
    pub brake_hands_over: bool,
    pub indicator_hands_over: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            stiffness: 1.0,
            offset: 0.0,
            corner_compensation: true,
            auto_resume: true,
            from_kmh: 20.0,
            takeover: 1.0,
            brake_hands_over: true,
            indicator_hands_over: true,
        }
    }
}

/// What the telemetry provides in one physics step
#[derive(Clone, Copy, Debug, Default)]
pub struct Measurement {
    pub dt: f64,
    /// Origin of the truck in the world
    pub pos: Point,
    /// Radians, counterclockwise from north
    pub heading: f64,
    pub speed: f64,
    /// Radians per second, left is positive
    pub yaw_rate: f64,
    /// Sum of all steering inputs, that is person plus assistant
    pub steering_input: f64,
    pub steering_effective: f64,
    /// Angle of the front wheels, radians, left is positive
    pub wheel_angle: f64,
    pub brake: f64,
    pub indicator: bool,
}

/// Dimensions of the truck from the configuration of the game
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dims {
    /// Metres in front of the origin
    pub front_axle: f64,
    pub rear_axle: f64,
    /// Kingpin to the centre of the trailer axles, 0 without a trailer
    pub trailer: f64,
}

impl Default for Dims {
    fn default() -> Self {
        Dims { front_axle: 1.5, rear_axle: -2.3, trailer: 0.0 }
    }
}

impl Dims {
    pub fn wheelbase(&self) -> f64 {
        (self.front_axle - self.rear_axle).clamp(2.5, 8.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Key,
    Steer,
    Indicator,
    Brake,
    Junction,
    MapEnds,
    NoLane,
    TooSlow,
    Backwards,
    LeftLane,
    SteeringHasNoEffect,
    Pause,
    Relocated,
}

impl Reason {
    pub fn text(self) -> &'static str {
        match self {
            Reason::Key => "key pressed",
            Reason::Steer => "you are steering",
            Reason::Indicator => "indicator on",
            Reason::Brake => "you are braking",
            Reason::Junction => "junction or fork ahead",
            Reason::MapEnds => "the lane ends on the map",
            Reason::NoLane => "no safe lane",
            Reason::TooSlow => "too slow",
            Reason::Backwards => "driving backwards",
            Reason::LeftLane => "too far from the lane centre",
            Reason::SteeringHasNoEffect => "the game does not accept the steering",
            Reason::Pause => "game paused",
            Reason::Relocated => "the truck was moved",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    /// Switched on, waiting for a safe lane
    Ready,
    Steers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    SwitchedOn,
    SwitchedOff(Reason),
    TookOver,
    HandedOver(Reason),
    /// About to hand over
    EarlyWarning(Reason),
    TooFast,
}

#[derive(Clone, Copy, Debug)]
pub struct Output {
    /// Steering share of the assistant, left is positive
    pub steering: f64,
    pub state: State,
    pub position: Option<Position>,
    pub event: Option<Event>,
}

/// Learns while driving how the truck reacts to steering
#[derive(Clone, Copy, Debug)]
struct Learned {
    /// Wheel angle per steering input
    uu: f64,
    uw: f64,
    /// Understeer: extra wheel angle needed per (m/s)²
    aa: f64,
    ab: f64,
    /// Input, delayed the way the wheels follow
    input: f64,
}

impl Learned {
    fn new() -> Self {
        // The initial values act like a few seconds of measurement and then fade
        Learned { uu: 4e-5, uw: 4e-5 * 0.6, aa: 4e5, ab: 4e5 * 0.0008, input: 0.0 }
    }

    fn steer_ratio(&self) -> f64 {
        (self.uw / self.uu).clamp(0.2, 1.3)
    }

    fn understeer(&self) -> f64 {
        (self.ab / self.aa).clamp(0.0, 0.004)
    }

    /// `missing` is the own steering share in case the game does not report it in the input
    fn learn(&mut self, m: &Measurement, wheelbase: f64, missing: f64) {
        self.input += (m.steering_input + missing - self.input) * (1.0 - (-m.dt / 0.12).exp());
        let u = self.input;
        if u.abs() > 0.004 && m.wheel_angle.is_finite() && m.wheel_angle * u > 0.0 {
            let v = (-m.dt / 20.0).exp();
            self.uu = self.uu * v + u * u * m.dt;
            self.uw = self.uw * v + u * m.wheel_angle * m.dt;
            // Do not completely forget on long straights what was learned before
            if self.uu < 4e-5 {
                self.uw *= 4e-5 / self.uu;
                self.uu = 4e-5;
            }
        }
        if m.speed > 8.0 && m.wheel_angle.abs() > 0.004 && m.yaw_rate * m.wheel_angle > 0.0 {
            let curvature = m.yaw_rate / m.speed;
            let more = (m.wheel_angle / (wheelbase * curvature) - 1.0).clamp(-0.5, 2.5);
            let a = m.speed * m.speed;
            let v = (-m.dt / 30.0).exp();
            self.aa = (self.aa * v + a * a * m.dt).max(1.0);
            self.ab = self.ab * v + a * more * m.dt;
        }
    }
}

pub struct Assistant {
    pub config: Settings,
    pub dims: Dims,
    state: State,
    route: Option<Route>,
    learned: Learned,
    /// 0 to 1, fades the steering in and out
    share: f64,
    fade_out: f64,
    steering: f64,
    /// values sent last, newest at the back
    sent: VecDeque<f64>,
    /// zero position of the steering wheel, follows slowly
    rest_position: f64,
    person: f64,
    /// Is the own share contained in the reported steering input? Plus the sums that show this.
    visible: bool,
    /// Measured delay in frames, plus the remaining movement of the person for every possible delay
    delay: Option<usize>,
    restlessness: [f64; DELAY_MAX],
    remainders: Option<[f64; DELAY_MAX]>,
    moved: f64,
    since_takeover: f64,
    gg: f64,
    ge: f64,
    steering_since: f64,
    no_effect: f64,
    integral: f64,
    beside: f64,
    calm_since: f64,
    warned: Option<Reason>,
    speed_warned: f64,
    guard: Option<Reason>,
    search_pause: f64,
    last_pos: Option<Point>,
    last_rear_axle: Option<Point>,
    /// By this angle the movement of the rear axle differs from the longitudinal direction of the truck
    slip: f64,
}

impl Assistant {
    pub fn new(config: Settings) -> Self {
        Assistant {
            config,
            dims: Dims::default(),
            state: State::Off,
            route: None,
            learned: Learned::new(),
            share: 0.0,
            fade_out: 0.25,
            steering: 0.0,
            sent: VecDeque::new(),
            rest_position: 0.0,
            person: 0.0,
            visible: true,
            delay: None,
            restlessness: [0.0; DELAY_MAX],
            remainders: None,
            moved: 0.0,
            since_takeover: 0.0,
            gg: 2e-4,
            ge: 2e-4,
            steering_since: 0.0,
            no_effect: 0.0,
            integral: 0.0,
            beside: 0.0,
            calm_since: 0.0,
            warned: None,
            speed_warned: 0.0,
            guard: None,
            search_pause: 0.0,
            last_pos: None,
            last_rear_axle: None,
            slip: 0.0,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn route(&self) -> Option<&Route> {
        self.route.as_ref()
    }

    /// (wheel angle per steering input, understeer)
    pub fn learned(&self) -> (f64, f64) {
        (self.learned.steer_ratio(), self.learned.understeer())
    }

    /// Steering share of the person, left is positive
    pub fn person(&self) -> f64 {
        self.person
    }

    pub fn toggle(&mut self) -> Event {
        if self.state == State::Off {
            self.state = State::Ready;
            self.guard = None;
            self.calm_since = 10.0;
            Event::SwitchedOn
        } else {
            self.hand_over(Reason::Key, 0.25);
            self.state = State::Off;
            Event::SwitchedOff(Reason::Key)
        }
    }

    /// Game paused, menu open or truck changed: set everything to zero at once
    pub fn halt_all(&mut self, reason: Reason) -> Option<Event> {
        let steered_before = self.state == State::Steers;
        if steered_before {
            self.state = State::Ready;
        }
        self.route = None;
        self.share = 0.0;
        self.steering = 0.0;
        self.sent.clear();
        self.remainders = None;
        self.calm_since = 0.0;
        self.last_pos = None;
        self.last_rear_axle = None;
        steered_before.then_some(Event::HandedOver(reason))
    }

    fn hand_over(&mut self, reason: Reason, duration: f64) -> Event {
        self.state = State::Ready;
        self.fade_out = duration;
        self.route = None;
        self.integral = 0.0;
        self.beside = 0.0;
        self.calm_since = 0.0;
        self.warned = None;
        self.search_pause = 0.0;
        self.guard = Some(reason);
        Event::HandedOver(reason)
    }

    /// Separates the share of the person from what the assistant itself has sent. The game processes sent
    /// values a few frames later; how many is measured while driving.
    fn determine_person(&mut self, m: &Measurement, dt: f64) {
        // Shortly after the takeover the person lets go of the steering wheel, that would distort both
        // measurements here
        self.since_takeover = if self.state == State::Steers { self.since_takeover + dt } else { 0.0 };
        let calm = self.since_takeover > 2.0;
        // Whether the game reports the own share in its steering input at all is not documented anywhere.
        // That is why it is checked while driving.
        if let Some(&g) = self.sent.get(self.sent.len().saturating_sub(3)).filter(|_| calm) {
            let v = (-dt / 60.0).exp();
            self.gg = self.gg * v + g * g * dt;
            self.ge = self.ge * v + g * m.steering_input * dt;
            let r = self.ge / self.gg;
            self.visible = if self.visible { r > 0.3 } else { r > 0.7 };
        }
        if !self.visible {
            self.person = m.steering_input;
            return;
        }
        let n = self.sent.len();
        let mut remainders = [m.steering_input; DELAY_MAX];
        for (i, r) in remainders.iter_mut().enumerate().take(n) {
            *r -= self.sent[n - 1 - i];
        }
        // The right delay is the one that leaves the calmest movement for the person.
        let v = (-dt / 8.0).exp();
        if let Some(old) = self.remainders.replace(remainders).filter(|_| n == DELAY_MAX && calm) {
            for i in 0..DELAY_MAX {
                self.restlessness[i] = self.restlessness[i] * v + (remainders[i] - old[i]).powi(2);
            }
            self.moved = self.moved * v + (self.sent[n - 1] - self.sent[n - 2]).powi(2);
        }
        let best = (0..DELAY_MAX).min_by(|&a, &b| self.restlessness[a].total_cmp(&self.restlessness[b])).unwrap_or(0);
        if self.moved > 3e-5 && self.restlessness[best] < 0.5 * self.restlessness[self.delay.unwrap_or(best)].max(1e-12) {
            self.delay = Some(best);
        }
        // The delay varies by one frame, and in the beginning it has not been measured yet. Then the value
        // that looks least like an intervention counts. A real intervention shifts all values at once.
        let possible = match self.delay {
            Some(i) => &remainders[i.saturating_sub(1)..(i + 2).min(DELAY_MAX)],
            None => &remainders[..],
        };
        let way = |x: &f64| (x - self.rest_position).abs();
        self.person = possible.iter().copied().min_by(|a, b| way(a).total_cmp(&way(b))).unwrap_or(m.steering_input);
    }

    /// In bends the truck slides slightly to the outside. Without this measurement that would look like
    /// driving at an angle, and the control would permanently stay too far outside.
    fn measure_slip(&mut self, m: &Measurement, rear: &Point, dt: f64) {
        if let Some(old) = self.last_rear_axle {
            let (dx, dz) = (rear.x - old.x, rear.z - old.z);
            if m.speed > 3.0 && dx.hypot(dz) > 0.02 && dt > 0.0 {
                let raw = norm(angle(dx, dz) - (m.heading - m.yaw_rate * dt * 0.5)).clamp(-0.08, 0.08);
                self.slip += (raw - self.slip) * (1.0 - (-dt / 0.4).exp());
            } else if m.speed <= 3.0 {
                self.slip = 0.0;
            }
        }
        self.last_rear_axle = Some(*rear);
    }

    /// From this deflection on the person is deliberately steering
    fn threshold(&self, speed: f64) -> f64 {
        // Deflection that would cause about 1 m/s² of lateral acceleration, within sensible limits
        let lateral = self.dims.wheelbase() / (self.learned.steer_ratio() * speed.max(3.0).powi(2));
        lateral.clamp(0.022, 0.10) * self.config.takeover.clamp(0.3, 4.0)
    }

    pub fn step(&mut self, m: &Measurement, net: &RoadNet) -> Output {
        let dt = m.dt.clamp(0.0, 0.1);
        let mut event = None;
        self.determine_person(m, dt);
        let missing = if self.visible { 0.0 } else { self.sent.back().copied().unwrap_or(0.0) };
        self.learned.learn(&Measurement { dt, ..*m }, self.dims.wheelbase(), missing);

        // Jump in the world: ferry, towing, quick travel
        let relocated = self.last_pos.is_some_and(|o| o.distance(&m.pos) > 5.0 + m.speed.abs() * 0.3);
        self.last_pos = Some(m.pos);
        if relocated {
            event = self.halt_all(Reason::Relocated);
            self.last_pos = Some(m.pos);
        }

        // The reference point is the rear axle: it follows the steering without a delay caused by the own
        // wheelbase
        let (sin, cos) = m.heading.sin_cos();
        let rear = Point {
            x: m.pos.x - sin * self.dims.rear_axle,
            y: m.pos.y,
            z: m.pos.z - cos * self.dims.rear_axle,
        };

        self.measure_slip(m, &rear, dt);
        let intervention = self.intervention(m, dt);
        let mut position = None;
        let mut goal = self.steering;

        if self.state == State::Steers {
            let reason = intervention.or_else(|| self.limits(m));
            if let Some(g) = reason {
                // If the person keeps steering in the same direction, the transition may be a little softer
                let along = (self.person - self.rest_position) * self.steering > 0.0;
                let duration = match g {
                    Reason::Steer if !along => 0.25,
                    _ => 0.5,
                };
                event = Some(self.hand_over(g, duration));
            }
        } else if self.state == State::Ready && intervention.is_none() && self.limits(m).is_none() {
            self.calm_since += dt;
        } else {
            self.calm_since = 0.0;
        }

        if self.state == State::Ready && event.is_none() {
            self.look_up(m, net, &rear, dt, &mut event);
        }

        if self.state == State::Steers {
            let reach = self.preview(m.speed);
            let route = self.route.as_mut().expect("no route while steering");
            route.lengthen(net, &rear, reach);
            let l = route.position(&rear);
            position = Some(l);
            let (u, e) = self.steer(m, &l, dt);
            goal = u;
            event = event.or(e);
            if let Some(g) = self.lane_check(m, &l, dt, &mut event) {
                event = Some(self.hand_over(g, 0.5));
            }
        }

        // Fading in and out
        if self.state == State::Steers {
            self.share = (self.share + dt / 0.5).min(1.0);
            self.steering = goal;
        } else {
            self.share = (self.share - dt / self.fade_out.max(0.05)).max(0.0);
            if self.share == 0.0 {
                self.steering = 0.0;
            }
        }
        let soft = self.share * self.share * (3.0 - 2.0 * self.share);
        let out = if self.steering.is_finite() { (self.steering * soft).clamp(-1.0, 1.0) } else { 0.0 };
        self.sent.push_back(out);
        while self.sent.len() > DELAY_MAX {
            self.sent.pop_front();
        }
        Output { steering: out, state: self.state, position, event }
    }

    fn preview(&self, speed: f64) -> f64 {
        (speed * 5.0).clamp(60.0, 160.0)
    }

    /// Is the person intervening right now?
    fn intervention(&mut self, m: &Measurement, dt: f64) -> Option<Reason> {
        if m.indicator && self.config.indicator_hands_over {
            return Some(Reason::Indicator);
        }
        if m.brake > 0.05 && self.config.brake_hands_over {
            return Some(Reason::Brake);
        }
        let threshold = self.threshold(m.speed);
        // The steering wheel can drift slowly because of its force feedback without anybody steering. That
        // is why the rest position follows slowly, but only a short way.
        let k = 1.0 - (-dt / 1.5).exp();
        if self.rest_position * self.person >= 0.0 && self.person.abs() < self.rest_position.abs() {
            // If you let go of the steering wheel, you let it run to the centre. That is not an
            // intervention.
            self.rest_position = self.person;
        } else {
            if self.rest_position * self.person < 0.0 {
                self.rest_position = 0.0; // beyond the centre only the part from the centre on counts
            }
            let limit = self.rest_position.abs().max(1.5 * threshold);
            self.rest_position = (self.rest_position + (self.person - self.rest_position) * k).clamp(-limit, limit);
        }
        let way = (self.person - self.rest_position).abs();

        // If nothing of what was sent arrives in the game, it looks like countersteering by exactly the
        // same amount.
        let sent = self.sent.back().copied().unwrap_or(0.0);
        let deaf = |x: f64| x.abs() < 0.1 * sent.abs();
        if sent.abs() > 0.4 * threshold && deaf(m.steering_input) && deaf(m.steering_effective) {
            self.no_effect += dt;
        } else {
            self.no_effect = (self.no_effect - dt).max(0.0);
        }
        if self.no_effect > 0.4 {
            return Some(Reason::SteeringHasNoEffect);
        }

        if way > threshold {
            self.steering_since += dt;
        } else {
            self.steering_since = 0.0;
        }
        (self.steering_since > 0.05 || way > 2.0 * threshold).then_some(Reason::Steer)
    }

    fn limits(&self, m: &Measurement) -> Option<Reason> {
        let ab = self.config.from_kmh.max(5.0) / 3.6;
        let steers = self.state == State::Steers;
        if m.speed < -0.5 {
            Some(Reason::Backwards)
        } else if m.speed < if steers { ab * 0.6 } else { ab } {
            Some(Reason::TooSlow)
        } else {
            None
        }
    }

    fn look_up(&mut self, m: &Measurement, net: &RoadNet, rear: &Point, dt: f64, event: &mut Option<Event>) {
        match self.guard {
            Some(Reason::SteeringHasNoEffect) => {
                self.state = State::Off;
                *event = Some(Event::SwitchedOff(Reason::SteeringHasNoEffect));
                return;
            }
            Some(_) if !self.config.auto_resume => {
                self.state = State::Off;
                return;
            }
            _ => {}
        }
        // After an intervention, first wait until the person has not done anything for a while
        let wait = match self.guard {
            None => 0.2,
            Some(Reason::Junction | Reason::MapEnds) => 2.0,
            Some(_) => 1.5,
        };
        self.search_pause -= dt;
        if self.calm_since < wait || self.search_pause > 0.0 || self.share > 0.0 {
            return;
        }
        self.search_pause = 0.2;
        let Some(mut route) = Route::begin(net, rear, m.heading) else { return };
        route.lengthen(net, rear, self.preview(m.speed));
        let l = route.position(rear);
        let skewed = norm(m.heading + self.slip - l.heading);
        let straight = skewed.abs() < 0.09;
        // Do not take over while the truck is just leaving the lane: fading in would come too late
        let turns = m.yaw_rate - route.curvature(l.s) * m.speed;
        let same = l.left + (skewed + 0.5 * turns) * m.speed;
        let (now, same) = (l.left + self.config.offset, same + self.config.offset);
        let limit = if same * now > 0.0 && same.abs() > now.abs() + 0.1 { 0.6 } else { 0.85 };
        let centred = now.abs() < 1.0 && same.abs() < limit;
        if straight && centred && l.rest > self.rest_at_least(m.speed) * 1.6 {
            self.route = Some(route);
            self.state = State::Steers;
            self.guard = None;
            self.warned = None;
            self.integral = 0.0;
            self.beside = 0.0;
            self.no_effect = 0.0;
            // What the person is holding right now, for example in a bend, counts as the starting position
            self.rest_position = self.person;
            self.steering = 0.0;
            *event = Some(Event::TookOver);
        }
    }

    /// At least this much known road has to be ahead of the truck
    fn rest_at_least(&self, speed: f64) -> f64 {
        speed * 1.0 + 4.0
    }

    fn steer(&mut self, m: &Measurement, l: &Position, dt: f64) -> (f64, Option<Event>) {
        let route = self.route.as_ref().expect("no route while steering");
        let v = m.speed.max(2.0);
        let wheelbase = self.dims.wheelbase();
        let (steer_ratio, under) = (self.learned.steer_ratio(), self.learned.understeer());

        // The wheel angle only takes effect after a delay, so take the curvature a little further ahead
        let k = route.curvature(l.s + v * 0.22 + wheelbase * 0.5);

        // In bends the trailer runs on the inside, so the truck may move half as much to the outside
        let outside = if self.config.corner_compensation {
            let middle = route.curvature(l.s);
            let inside = self.dims.trailer.powi(2) * 0.5 * middle;
            (0.5 * inside).clamp(-0.35, 0.35)
        } else {
            0.0
        };
        // In a left bend the outside is on the right, so the target offset goes to the right
        let target = -self.config.offset.clamp(-0.8, 0.8) - outside;
        let lateral = (l.left - target).clamp(-1.5, 1.5);
        let skewed = norm(m.heading + self.slip - l.heading).sin();

        // Return: the deviation fades over the distance `way`, well damped
        let way = (v * 1.05).max(7.5) / self.config.stiffness.clamp(0.5, 1.6).sqrt();
        let ret = lateral / (way * way) + 2.0 * 0.95 * skewed / way;

        // Slow compensation for crosswind, road slope and small errors
        if self.share >= 1.0 && lateral.abs() < 0.8 {
            self.integral = (self.integral + lateral * dt * 0.10).clamp(-0.35, 0.35);
        }
        let k_target = k - ret - self.integral / (way * way);

        // More lateral acceleration than sensible is never requested
        let k_max = 4.2 / (v * v);
        let k_target = k_target.clamp(-k_max, k_max);
        let wheel_angle = (wheelbase * k_target).atan() * (1.0 + under * v * v);
        // Leave small movements to the person, but compensate a permanent offset of the steering wheel
        let goal = (wheel_angle / steer_ratio - self.rest_position).clamp(-0.9, 0.9);

        // The soft return and the smoothed route make it gentle. The limit here only catches outliers; if
        // it were tighter, it would make the truck oscillate.
        let speed_max = (14.0 * wheelbase / (steer_ratio * v * v)).clamp(0.12, 2.0) * dt;
        let u = self.steering + (goal - self.steering).clamp(-speed_max, speed_max);

        // Warn before bends that are taken too fast, nothing here brakes
        self.speed_warned -= dt;
        let sharp = route.strongest_curvature(l.s, l.s + v * 3.0) * v * v;
        let mut event = None;
        if sharp > 3.2 && self.speed_warned <= 0.0 {
            self.speed_warned = 8.0;
            event = Some(Event::TooFast);
        }
        (u, event)
    }

    fn lane_check(&mut self, m: &Measurement, l: &Position, dt: f64, event: &mut Option<Event>) -> Option<Reason> {
        let route = self.route.as_ref()?;
        let reason = match route.end {
            RouteEnd::Pending => None,
            RouteEnd::Junction => Some(Reason::Junction),
            RouteEnd::Gap => Some(Reason::MapEnds),
        };
        if let Some(g) = reason {
            if l.rest < self.rest_at_least(m.speed) {
                return Some(g);
            }
            if l.rest < m.speed * 4.0 + 10.0 && self.warned != Some(g) {
                self.warned = Some(g);
                *event = event.or(Some(Event::EarlyWarning(g)));
            }
        }
        let skewed = norm(m.heading - l.heading).abs();
        if l.left.abs() > 1.25 || skewed > 0.35 {
            self.beside += dt;
        } else {
            self.beside = 0.0;
        }
        (self.beside > 0.5 || l.left.abs() > 2.2).then_some(Reason::LeftLane)
    }
}
