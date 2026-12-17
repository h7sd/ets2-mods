//! Simulated truck with trailer, only for the simulation and the test run.

use crate::road_map::{norm, Point};
use crate::controller::{Dims, Measurement};
use std::collections::VecDeque;

/// One frame at 60 frames per second
pub const DT: f64 = 1.0 / 60.0;

pub struct Rng(pub u64);

impl Rng {
    pub fn next_ones(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next_ones()
    }
}

/// Properties that the assistant does not know and has to find out by itself
#[derive(Clone, Copy)]
pub struct Truck {
    pub dims: Dims,
    /// Wheel angle at full steering lock
    pub steer_ratio: f64,
    /// Inverse of the tyre stiffness front and rear, rad per m/s²
    pub slip_front: f64,
    pub slip_rear: f64,
    /// Frames until a sent value arrives in the game
    pub delay: usize,
    /// Time constant of the steering in seconds
    pub lag: f64,
    /// Crosswind as lateral acceleration
    pub wind: f64,
}

impl Truck {
    pub fn normal() -> Self {
        Truck {
            dims: Dims { front_axle: 1.4, rear_axle: -2.4, trailer: 7.8 },
            steer_ratio: 0.70,
            slip_front: 0.010,
            slip_rear: 0.007,
            delay: 2,
            lag: 0.10,
            wind: 0.0,
        }
    }
    pub fn random(z: &mut Rng) -> Self {
        let rear = z.between(0.004, 0.009);
        Truck {
            dims: Dims {
                front_axle: 1.4,
                rear_axle: -z.between(2.1, 3.4),
                trailer: if z.next_ones() < 0.15 { 0.0 } else { z.between(6.0, 9.0) },
            },
            steer_ratio: z.between(0.45, 0.95),
            // Measured in the game: hardly any understeer, the wheels follow the input almost at once
            slip_front: rear + z.between(0.0005, 0.007),
            slip_rear: rear,
            delay: 1 + (z.next_ones() * 3.0) as usize,
            lag: z.between(0.02, 0.15),
            wind: z.between(-0.25, 0.25),
        }
    }
}

/// Steering wheel with force feedback that nobody holds. Modelled on a recorded trip with a Logitech G923: in a
/// bend the force turns the wheel against the steering of the assistant, at 55 km/h until only half of it is left.
#[derive(Clone, Copy)]
pub struct Wheel {
    /// Strength of the force: deflection of the wheel per steering of the truck from 55 km/h on
    pub force: f64,
    /// Where the released wheel stands on a straight road
    pub rest: f64,
}

impl Wheel {
    pub const G923: Wheel = Wheel { force: 1.2, rest: 0.014 };

    /// New position of the released wheel after one frame
    pub fn turn(&self, hand: f64, steering: f64, speed: f64, dt: f64) -> f64 {
        const FRICTION: f64 = 0.012;
        let target = self.rest - self.force * (speed / 15.3).min(1.0) * steering;
        let way = target - hand;
        // A wheel that is already where the force wants it stays there
        hand + way.signum() * (way.abs() - FRICTION).max(0.0) * (dt / 0.35).min(1.0)
    }
}

pub struct Drive {
    pub truck: Truck,
    pub pos: Point,
    pub heading: f64,
    pub speed: f64,
    pub lateral: f64,
    pub yaw: f64,
    pub steering: f64,
    pub trailer: f64,
    pub session: VecDeque<f64>,
    /// Duration of a frame in seconds
    pub dt: f64,
}

impl Drive {
    pub fn new(truck: Truck, rear_axle: Point, heading: f64, speed: f64) -> Self {
        let h = truck.dims.rear_axle;
        let (s, c) = heading.sin_cos();
        Drive {
            pos: Point { x: rear_axle.x + s * h, y: rear_axle.y, z: rear_axle.z + c * h },
            truck,
            heading,
            speed,
            lateral: 0.0,
            yaw: 0.0,
            steering: 0.0,
            trailer: heading,
            session: VecDeque::new(),
            dt: DT,
        }
    }

    /// Puts the truck and trailer into steady driving through a bend and returns the steering for it
    pub fn settled(&mut self, curvature: f64) -> f64 {
        let (l, v) = (self.truck.dims.wheelbase(), self.speed);
        let a = curvature * v * v;
        self.yaw = curvature * v;
        self.lateral = v * (0.55 * l * curvature - self.truck.slip_rear * a);
        self.steering = (l * curvature + (self.truck.slip_front - self.truck.slip_rear) * a) / self.truck.steer_ratio;
        self.trailer = self.heading - (self.truck.dims.trailer * curvature).clamp(-0.9, 0.9).asin();
        self.session.extend(std::iter::repeat_n(self.steering, self.truck.delay));
        self.steering
    }

    pub fn place(&self, front: f64) -> Point {
        let (s, c) = self.heading.sin_cos();
        Point { x: self.pos.x - s * front, y: self.pos.y, z: self.pos.z - c * front }
    }

    /// Centre of the trailer axles
    pub fn tail(&self) -> Option<Point> {
        (self.truck.dims.trailer > 0.0).then(|| {
            let k = self.place(self.truck.dims.rear_axle + 0.6);
            let (s, c) = self.trailer.sin_cos();
            Point { x: k.x + s * self.truck.dims.trailer, y: k.y, z: k.z + c * self.truck.dims.trailer }
        })
    }

    /// One frame further. `input_value` is the sum of person and assistant.
    pub fn step(&mut self, input_value: f64, acceleration: f64) {
        self.session.push_back(input_value);
        let applied = if self.session.len() > self.truck.delay { self.session.pop_front().unwrap() } else { 0.0 };
        const PARTS: usize = 8;
        let dt = self.dt / PARTS as f64;
        let l = self.truck.dims.wheelbase();
        // Single-track model with the centre of gravity near the front axle
        let (lv, lh) = (0.45 * l, 0.55 * l);
        for _ in 0..PARTS {
            self.steering += (applied.clamp(-1.0, 1.0) - self.steering) * (dt / self.truck.lag).min(1.0);
            let rad = self.steering * self.truck.steer_ratio;
            self.speed = (self.speed + acceleration * dt).max(0.5);
            let v = self.speed.max(3.0);
            // Lateral force per axle in m/s² (relative to the load on that axle)
            let av = ((rad - (self.lateral + lv * self.yaw) / v) / self.truck.slip_front).clamp(-7.0, 7.0);
            let ah = ((lh * self.yaw - self.lateral) / v / self.truck.slip_rear).clamp(-7.0, 7.0);
            let (fv, fh) = (av * lh / l, ah * lv / l);
            let inertia = lv * lh * 1.1;
            self.lateral += (fv + fh + self.truck.wind - v * self.yaw) * dt;
            self.yaw += ((fv * lv - fh * lh) / inertia) * dt;
            self.heading = norm(self.heading + self.yaw * dt);
            // The origin of the model is at 0, the centre of gravity at `sp` in front of it
            let sp = self.truck.dims.front_axle - lv;
            let lateral = self.lateral - sp * self.yaw;
            let (s, c) = self.heading.sin_cos();
            self.pos.x += (-s * self.speed - c * lateral) * dt;
            self.pos.z += (-c * self.speed + s * lateral) * dt;
            if self.truck.dims.trailer > 0.0 {
                self.trailer +=
                    norm(self.heading - self.trailer).sin() * self.speed / self.truck.dims.trailer * dt;
            }
        }
    }

    pub fn measurement(&self, input_value: f64, z: &mut Rng) -> Measurement {
        Measurement {
            dt: self.dt,
            pos: self.pos,
            heading: norm(self.heading + z.between(-2e-4, 2e-4)),
            speed: self.speed,
            yaw_rate: self.yaw + z.between(-1e-3, 1e-3),
            steering_input: input_value,
            steering_effective: self.steering,
            wheel_angle: self.steering * self.truck.steer_ratio,
            brake: 0.0,
            indicator: false,
        }
    }
}
