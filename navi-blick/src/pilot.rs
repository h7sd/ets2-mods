//! Die Kamerafahrt: rechnet für jedes Bild aus, wie weit sich die Kamera drehen soll.
//!
//! Das Spiel dreht die Innenkamera pro Bild um `Wert × Empfindlichkeit` Grad, solange
//! `camrotate` gedrückt ist. Wo die Kamera wirklich steht, meldet es über `truck.head.offset`.
//! Beides zusammen ergibt eine Regelung: vorausberechnete Bahn plus Korrektur der Abweichung.

/// Blickrichtung in Grad. Links und oben sind positiv.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub yaw: f64,
    pub pitch: f64,
}

impl View {
    fn axes(self) -> [f64; 2] {
        [self.yaw, self.pitch]
    }
}

/// Was im nächsten Bild an das Spiel gehen soll.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Output {
    pub rotate: bool,
    pub left_right: f32,
    pub up_down: f32,
    pub zoom: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Steht auf dem Display.
    AtDisplay,
    /// Ist wieder dort, wo die Fahrt losging.
    Home,
    /// Die Kamera hat nicht reagiert, zum Beispiel weil die Außenansicht an ist.
    NoResponse,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Dauer einer mittleren Fahrt in Sekunden.
    pub duration: f64,
    pub zoom: bool,
}

/// `mouse_sensitivity` der SCS-Kameras. Andere Werte lernt die Regelung beim Fahren.
const USUAL_GAIN: f64 = 0.3;
/// Anteil der Abweichung, der pro Bild ausgeglichen wird. Bleibt auch dann ruhig, wenn das
/// Spiel ein oder zwei Bilder später reagiert.
const CORRECTION: f64 = 0.2;
/// Ab hier gilt das Ziel als erreicht (Grad).
const CLOSE_ENOUGH: f64 = 0.12;
/// So lange darf die Kamera auf der Stelle stehen, bevor die Fahrt als beendet gilt.
const SETTLE_SECONDS: f64 = 0.5;
const SETTLE_FRAMES: u32 = 20;
const LONGEST_SETTLE: f64 = 5.0;
/// Dreht der Fahrer die Kamera so weit (Grad) vom Display weg, ist er nicht mehr dort.
const LOOK_AWAY: f64 = 15.0;
/// Geradeaus, falls es keinen Blick von vorher gibt.
const STRAIGHT: [f64; 2] = [0.0, -7.0];
/// Der Zoom des Spiels dauert 0,2 Sekunden. Er beginnt, wenn die Kamera schon unterwegs ist.
const ZOOM_FROM: f64 = 0.45;
const UNDO_FRAMES: u32 = 8;

/// Sanfte Bahn von einem Winkel zum anderen: startet mit dem vorhandenen Schwung, endet im Stand.
#[derive(Clone, Copy, Debug)]
struct Path {
    c: [f64; 6],
    duration: f64,
    to: f64,
}

impl Path {
    fn new(from: f64, speed: f64, to: f64, duration: f64) -> Self {
        let (d, v) = (to - from, speed * duration);
        Path { c: [from, v, 0.0, 10.0 * d - 6.0 * v, -15.0 * d + 8.0 * v, 6.0 * d - 3.0 * v], duration, to }
    }

    fn at(&self, t: f64) -> f64 {
        if t >= self.duration {
            return self.to;
        }
        let s = t / self.duration;
        self.c.iter().rev().fold(0.0, |sum, c| sum * s + c)
    }

    /// Tempo in Grad pro Sekunde.
    fn speed(&self, t: f64) -> f64 {
        if t >= self.duration {
            return 0.0;
        }
        let s = t / self.duration;
        (1..6).rev().fold(0.0, |sum, i| sum * s + i as f64 * self.c[i]) / self.duration
    }
}

#[derive(Debug)]
struct Flight {
    to_display: bool,
    path: [Path; 2],
    time: f64,
    frames: u32,
    /// Bahnpunkt, an dem die Kamera jetzt sein müsste.
    expected: [f64; 2],
    close: u32,
    /// Kleinste Abweichung seit dem Ende der Bahn, wann sie auftrat und wie viele Bilder das her ist.
    best: f64,
    best_time: f64,
    stuck: u32,
    /// Summe der geschickten Werte, um sie notfalls zurückzunehmen.
    sent: [f64; 2],
    start: [f64; 2],
}

#[derive(Debug)]
enum State {
    Normal,
    Flying(Flight),
    AtDisplay { at: [f64; 2] },
    Undo { left: u32, part: [f64; 2] },
}

#[derive(Debug)]
pub struct Pilot {
    state: State,
    /// Blick vor der Fahrt, dorthin geht es zurück.
    home: [f64; 2],
    view: Option<[f64; 2]>,
    last_sent: [f64; 2],
    gain: f64,
    /// Laufende Summen, aus denen die Empfindlichkeit geschätzt wird.
    learned: (f64, f64),
}

impl Default for Pilot {
    fn default() -> Self {
        Pilot {
            state: State::Normal,
            home: [0.0; 2],
            view: None,
            last_sent: [0.0; 2],
            gain: USUAL_GAIN,
            learned: (0.0, 0.0),
        }
    }
}

impl Pilot {
    pub fn at_display(&self) -> bool {
        matches!(self.state, State::AtDisplay { .. })
    }

    pub fn is_moving(&self) -> bool {
        matches!(self.state, State::Flying(_) | State::Undo { .. })
    }

    /// Aktueller Blick, falls das Spiel ihn gerade meldet.
    pub fn view(&self) -> Option<View> {
        self.view.map(|[yaw, pitch]| View { yaw, pitch })
    }

    /// Vergisst eine laufende Fahrt, etwa nach einem LKW-Wechsel.
    pub fn reset(&mut self) {
        *self = Pilot { gain: self.gain, ..Pilot::default() };
    }

    /// Der jetzige Blick ist der aufs Display. Der nächste Tastendruck führt von hier zurück.
    pub fn park(&mut self) {
        if let (State::Normal, Some(at)) = (&self.state, self.view) {
            self.home = STRAIGHT;
            self.state = State::AtDisplay { at };
        }
    }

    /// Taste gedrückt: hin zum Display oder zurück. Während der Fahrt kehrt sie um.
    /// `false`, wenn das Spiel gerade keine Blickrichtung meldet.
    pub fn toggle(&mut self, display: View, settings: Settings) -> bool {
        let Some(now) = self.view else { return false };
        // Beim Umkehren geht es auf der alten Bahn weiter, sonst gäbe es einen Ruck.
        let (to_display, from, speed) = match &self.state {
            State::Normal => {
                self.home = now;
                (true, now, [0.0; 2])
            }
            State::AtDisplay { .. } => (false, now, [0.0; 2]),
            State::Flying(f) => (!f.to_display, f.expected, [0, 1].map(|i| f.path[i].speed(f.time))),
            State::Undo { .. } => return false,
        };
        let goal = if to_display { display.axes() } else { self.home };
        let distance = (goal[0] - from[0]).hypot(goal[1] - from[1]);
        let duration = settings.duration * (distance / 40.0).clamp(0.6, 1.6);
        self.state = State::Flying(Flight {
            to_display,
            path: [0, 1].map(|i| Path::new(from[i], speed[i], goal[i], duration)),
            time: 0.0,
            frames: 0,
            expected: from,
            close: 0,
            best: f64::INFINITY,
            best_time: 0.0,
            stuck: 0,
            sent: [0.0; 2],
            start: from,
        });
        true
    }

    /// Ein Bild weiter. `heading` und `pitch` kommen so vom Spiel (1 = 360 Grad).
    pub fn step(&mut self, dt: f64, head: Option<(f64, f64)>, settings: Settings) -> (Output, Option<Outcome>) {
        let dt = dt.clamp(0.0005, 0.1);
        let before = self.view;
        self.view = head.map(|(heading, pitch)| {
            let pitch = pitch * 360.0;
            [unwrap(heading * 360.0, before.map_or(0.0, |v| v[0])), pitch - 360.0 * (pitch / 360.0).round()]
        });
        if let (Some(a), Some(b)) = (before, self.view) {
            self.learn([b[0] - a[0], b[1] - a[1]]);
        }
        let (output, values, outcome) = self.advance(dt, settings);
        self.last_sent = values;
        (output, outcome)
    }

    fn advance(&mut self, dt: f64, settings: Settings) -> (Output, [f64; 2], Option<Outcome>) {
        let still = |zoom| (Output { zoom, ..Output::default() }, [0.0; 2]);
        match &mut self.state {
            State::Normal => {
                let (o, v) = still(false);
                (o, v, None)
            }
            State::AtDisplay { at } => {
                let away = self.view.is_some_and(|v| (v[0] - at[0]).hypot(v[1] - at[1]) > LOOK_AWAY);
                let (o, v) = still(settings.zoom && self.view.is_some() && !away);
                if away {
                    self.state = State::Normal;
                }
                (o, v, None)
            }
            State::Undo { left, part } => {
                if *left == 0 {
                    self.state = State::Normal;
                    let (o, v) = still(false);
                    return (o, v, Some(Outcome::NoResponse));
                }
                *left -= 1;
                let part = *part;
                (turn(part, false), part, None)
            }
            State::Flying(f) => {
                let Some(now) = self.view else {
                    // Andere Kamera: nichts mehr anfassen.
                    self.state = State::Normal;
                    let (o, v) = still(false);
                    return (o, v, Some(Outcome::NoResponse));
                };
                f.frames += 1;
                if f.unanswered(now) {
                    let part = f.sent.map(|s| -s / UNDO_FRAMES as f64);
                    self.state = State::Undo { left: UNDO_FRAMES - 1, part };
                    return (turn(part, false), part, None);
                }
                f.time += dt;
                let duration = f.path[0].duration;
                let error = [f.expected[0] - now[0], f.expected[1] - now[1]];
                if f.time > duration {
                    let left = error[0].hypot(error[1]);
                    f.close = if left < CLOSE_ENOUGH { f.close + 1 } else { 0 };
                    f.stuck += 1;
                    if left < f.best - 0.02 {
                        (f.best, f.best_time, f.stuck) = (left, f.time, 0);
                    }
                    let waited = f.time > f.best_time + SETTLE_SECONDS && f.stuck >= SETTLE_FRAMES
                        || f.time > duration + LONGEST_SETTLE;
                    if f.close >= 2 || waited {
                        let to_display = f.to_display;
                        self.state = if to_display { State::AtDisplay { at: now } } else { State::Normal };
                        let (o, v) = still(to_display && settings.zoom);
                        return (o, v, Some(if to_display { Outcome::AtDisplay } else { Outcome::Home }));
                    }
                }
                let next = [f.path[0].at(f.time), f.path[1].at(f.time)];
                let mut values = [0.0; 2];
                for i in 0..2 {
                    let degrees = next[i] - f.expected[i] + CORRECTION * error[i];
                    values[i] = -degrees / self.gain;
                    f.sent[i] += values[i];
                }
                f.expected = next;
                let zoom = settings.zoom && f.to_display && f.time >= ZOOM_FROM * duration;
                (turn(values, zoom), values, None)
            }
        }
    }

    /// Vergleicht, was geschickt wurde, mit dem, was sich gedreht hat.
    fn learn(&mut self, moved: [f64; 2]) {
        if !matches!(self.state, State::Flying(_)) {
            return;
        }
        for (sent, moved) in self.last_sent.into_iter().zip(moved) {
            // Steht die Kamera am Anschlag oder reagiert sie noch nicht, sagt das nichts aus.
            if moved.abs() < 1e-4 {
                continue;
            }
            self.learned.0 = self.learned.0 * 0.99 - moved * sent;
            self.learned.1 = self.learned.1 * 0.99 + sent * sent;
        }
        // Erst ab rund einem Grad Bewegung ist die Schätzung brauchbar.
        if self.learned.1 * USUAL_GAIN * USUAL_GAIN > 0.5 {
            let gain = self.learned.0 / self.learned.1;
            if (0.03..=3.0).contains(&gain) {
                self.gain += 0.2 * (gain - self.gain);
            }
        }
    }
}

impl Flight {
    /// Die Kamera sollte sich längst gedreht haben, hat es aber nicht (oder falsch herum).
    fn unanswered(&self, now: [f64; 2]) -> bool {
        let wanted = [0, 1].map(|i| self.expected[i] - self.start[i]);
        let length = wanted[0].hypot(wanted[1]);
        if self.time < 0.2 || self.frames < 8 || length < 2.5 {
            return false;
        }
        let along = (0..2).map(|i| (now[i] - self.start[i]) * wanted[i]).sum::<f64>() / length;
        along < 0.1 * length
    }
}

fn turn(values: [f64; 2], zoom: bool) -> Output {
    Output { rotate: true, left_right: values[0] as f32, up_down: values[1] as f32, zoom }
}

/// Die Innenkamera dreht sich weiter als 180 Grad. Nimmt von den möglichen Winkeln den, der zum
/// letzten passt.
fn unwrap(yaw: f64, last: f64) -> f64 {
    let base = yaw - 360.0 * (yaw / 360.0).round();
    [base - 360.0, base, base + 360.0]
        .into_iter()
        .filter(|y| y.abs() <= 250.0)
        .min_by(|a, b| (a - last).abs().total_cmp(&(b - last).abs()))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    const SETTINGS: Settings = Settings { duration: 0.9, zoom: true };

    /// Rechnet die Innenkamera so nach, wie das Spiel 1.62.3.3 es tut.
    struct Game {
        yaw: f64,
        pitch: f64,
        sensitivity: f64,
        /// Um so viele Bilder kommen die Eingaben später an.
        late: usize,
        queue: VecDeque<Output>,
        zoom: f64,
        mouse: f64,
        inside: bool,
        /// Größter Wert, den das Spiel annimmt.
        most: f64,
    }

    impl Game {
        fn new(yaw: f64, pitch: f64) -> Self {
            Game { yaw, pitch, sensitivity: 0.3, late: 0, queue: VecDeque::new(), zoom: 1.0, mouse: 0.0, inside: true, most: f64::INFINITY }
        }

        fn frame(&mut self, dt: f64, output: Output) -> Option<(f64, f64)> {
            self.queue.push_back(output);
            let o = if self.queue.len() > self.late { self.queue.pop_front().unwrap() } else { Output::default() };
            if self.inside {
                if o.rotate {
                    let limit = |v: f32| (v as f64).clamp(-self.most, self.most);
                    self.yaw += (self.mouse - limit(o.left_right)) * self.sensitivity;
                    self.pitch += -limit(o.up_down) * self.sensitivity;
                }
                self.yaw = self.yaw.clamp(-130.0, 165.0);
                self.pitch = self.pitch.clamp(-45.0, 53.0);
            }
            let goal = if o.zoom { 0.5 } else { 1.0 };
            self.zoom += (goal - self.zoom).clamp(-2.5 * dt, 2.5 * dt);
            Some(((self.yaw / 360.0).rem_euclid(1.0), self.pitch / 360.0))
        }
    }

    struct Run {
        outcome: Option<Outcome>,
        seconds: f64,
        yaw: Vec<f64>,
    }

    fn run(pilot: &mut Pilot, game: &mut Game, fps: f64, limit: f64) -> Run {
        let dt = 1.0 / fps;
        let mut head = game.frame(dt, Output::default());
        let mut r = Run { outcome: None, seconds: 0.0, yaw: vec![] };
        while r.seconds < limit {
            let (output, outcome) = pilot.step(dt, head, SETTINGS);
            assert!(output.left_right.is_finite() && output.up_down.is_finite());
            head = game.frame(dt, output);
            r.seconds += dt;
            r.yaw.push(game.yaw);
            if outcome.is_some() {
                r.outcome = outcome;
                break;
            }
        }
        r
    }

    fn seen(pilot: &mut Pilot, game: &mut Game) {
        let head = game.frame(0.01, Output::default());
        pilot.step(0.01, head, SETTINGS);
    }

    const DISPLAY: View = View { yaw: -32.0, pitch: -18.0 };

    #[test]
    fn flies_to_the_display_and_back() {
        for fps in [25.0, 60.0, 165.0, 400.0] {
            for late in 0..=2 {
                let (mut pilot, mut game) = (Pilot::default(), Game::new(4.0, -6.0));
                game.late = late;
                seen(&mut pilot, &mut game);
                assert!(pilot.toggle(DISPLAY, SETTINGS));
                let r = run(&mut pilot, &mut game, fps, 3.0);
                let what = format!("{fps} Bilder/s, {late} verzögert: {:.2} {:.2}", game.yaw, game.pitch);
                assert_eq!(r.outcome, Some(Outcome::AtDisplay), "{what}");
                assert!((game.yaw + 32.0).abs() < 0.5 && (game.pitch + 18.0).abs() < 0.5, "{what}");
                assert!(r.seconds < 1.6, "{what} dauert {:.2}", r.seconds);
                run(&mut pilot, &mut game, fps, 0.3);
                assert!((game.zoom - 0.5).abs() < 1e-6, "{what} Zoom {}", game.zoom);

                assert!(pilot.toggle(DISPLAY, SETTINGS));
                assert_eq!(run(&mut pilot, &mut game, fps, 3.0).outcome, Some(Outcome::Home));
                assert!((game.yaw - 4.0).abs() < 0.5 && (game.pitch + 6.0).abs() < 0.5);
                assert!((game.zoom - 1.0).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn movement_is_smooth() {
        for fps in [60.0, 165.0] {
            let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
            seen(&mut pilot, &mut game);
            pilot.toggle(DISPLAY, SETTINGS);
            let yaw = run(&mut pilot, &mut game, fps, 3.0).yaw;
            let speed: Vec<f64> = yaw.windows(2).map(|w| (w[1] - w[0]) * fps).collect();
            // Nie zurück, nie übers Ziel hinaus.
            assert!(speed.iter().all(|s| *s < 0.5), "{speed:?}");
            assert!(yaw.iter().all(|y| *y > -32.3));
            // Kein Ruck: das Tempo ändert sich pro Bild nur wenig.
            let jerk = speed.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
            let top = speed.iter().fold(0.0f64, |a, s| a.max(s.abs()));
            assert!(jerk < top * 12.0 / fps * 1.5, "Ruck {jerk:.1} bei Tempo {top:.1}");
        }
    }

    #[test]
    fn other_sensitivity_is_learned() {
        for sensitivity in [0.1, 0.16, 0.6, 1.0] {
            let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
            game.sensitivity = sensitivity;
            seen(&mut pilot, &mut game);
            pilot.toggle(DISPLAY, SETTINGS);
            let r = run(&mut pilot, &mut game, 60.0, 3.0);
            assert_eq!(r.outcome, Some(Outcome::AtDisplay), "{sensitivity}");
            assert!((game.yaw + 32.0).abs() < 0.5, "{sensitivity}: {}", game.yaw);
            assert!((pilot.gain - sensitivity).abs() < 0.15 * sensitivity, "{sensitivity}: {}", pilot.gain);
            // Die zweite Fahrt sitzt von Anfang an.
            pilot.toggle(DISPLAY, SETTINGS);
            let back = run(&mut pilot, &mut game, 60.0, 3.0);
            assert!(back.yaw.iter().all(|y| *y < 0.5), "{sensitivity} schießt übers Ziel");
        }
    }

    #[test]
    fn key_during_flight_turns_around_softly() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
        seen(&mut pilot, &mut game);
        pilot.toggle(DISPLAY, SETTINGS);
        let there = run(&mut pilot, &mut game, 165.0, 0.45).yaw;
        assert!(game.yaw < -8.0 && game.yaw > -28.0);
        pilot.toggle(DISPLAY, SETTINGS);
        let back = run(&mut pilot, &mut game, 165.0, 3.0);
        assert_eq!(back.outcome, Some(Outcome::Home));
        assert!(game.yaw.abs() < 0.5);
        let all: Vec<f64> = there.into_iter().chain(back.yaw).collect();
        let speed: Vec<f64> = all.windows(2).map(|w| (w[1] - w[0]) * 165.0).collect();
        let jump = speed.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
        assert!(jump < 12.0, "Tempo springt um {jump:.1} Grad/s");
    }

    #[test]
    fn mouse_during_flight_does_not_spoil_it() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
        game.mouse = 0.4;
        seen(&mut pilot, &mut game);
        pilot.toggle(DISPLAY, SETTINGS);
        let r = run(&mut pilot, &mut game, 165.0, 3.0);
        assert_eq!(r.outcome, Some(Outcome::AtDisplay));
        assert!((game.yaw + 32.0).abs() < 1.0, "{}", game.yaw);
    }

    #[test]
    fn outside_view_is_put_back() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
        game.inside = false;
        seen(&mut pilot, &mut game);
        pilot.toggle(DISPLAY, SETTINGS);
        // Die Außenkamera bekommt die Werte trotzdem, am Ende muss die Summe Null sein.
        let (mut sum, mut outcome, mut frames) = ([0.0f64; 2], None, 0);
        while outcome.is_none() && frames < 1000 {
            let (o, done) = pilot.step(1.0 / 60.0, Some((0.0, -7.0 / 360.0)), SETTINGS);
            sum[0] += o.left_right as f64;
            sum[1] += o.up_down as f64;
            outcome = done;
            frames += 1;
        }
        assert_eq!(outcome, Some(Outcome::NoResponse));
        assert!(frames < 60, "{frames}");
        assert!(sum[0].abs() < 0.01 && sum[1].abs() < 0.01, "{sum:?}");
        assert_eq!(pilot.step(0.01, Some((0.0, 0.0)), SETTINGS).0, Output::default());
    }

    #[test]
    fn camera_change_stops_at_once() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
        seen(&mut pilot, &mut game);
        pilot.toggle(DISPLAY, SETTINGS);
        run(&mut pilot, &mut game, 60.0, 0.3);
        let (output, outcome) = pilot.step(0.016, None, SETTINGS);
        assert_eq!((output, outcome), (Output::default(), Some(Outcome::NoResponse)));
        assert!(!pilot.toggle(DISPLAY, SETTINGS), "ohne Blickrichtung darf nichts losfahren");
    }

    #[test]
    fn unreachable_view_ends_at_the_stop() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
        seen(&mut pilot, &mut game);
        pilot.toggle(View { yaw: -30.0, pitch: -70.0 }, SETTINGS);
        let r = run(&mut pilot, &mut game, 60.0, 4.0);
        assert_eq!(r.outcome, Some(Outcome::AtDisplay));
        assert_eq!(game.pitch, -45.0);
        assert_eq!(pilot.step(0.016, Some((0.9, -0.1)), SETTINGS).0, Output { zoom: true, ..Output::default() });
    }

    #[test]
    fn finds_home_from_behind_the_shoulder() {
        for start in [150.0, -125.0] {
            let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
            seen(&mut pilot, &mut game);
            // Der Fahrer schaut sich um, das Spiel meldet nur Werte von 0 bis 1.
            for _ in 0..100 {
                game.yaw += start / 100.0;
                seen(&mut pilot, &mut game);
            }
            pilot.toggle(DISPLAY, SETTINGS);
            let r = run(&mut pilot, &mut game, 60.0, 4.0);
            assert_eq!(r.outcome, Some(Outcome::AtDisplay));
            assert!((game.yaw + 32.0).abs() < 0.5);
        }
        assert_eq!(unwrap(185.0, 180.0), 185.0);
        assert_eq!(unwrap(175.0, -184.0), -185.0);
        assert_eq!(unwrap(0.0, 200.0), 0.0);
    }

    #[test]
    fn arrives_even_if_the_game_limits_the_values() {
        for fps in [25.0, 60.0, 165.0] {
            let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
            game.most = 1.0;
            seen(&mut pilot, &mut game);
            pilot.toggle(DISPLAY, SETTINGS);
            let r = run(&mut pilot, &mut game, fps, 8.0);
            assert_eq!(r.outcome, Some(Outcome::AtDisplay), "{fps}");
            assert!((game.yaw + 32.0).abs() < 0.5, "{fps}: {}", game.yaw);
        }
    }

    #[test]
    fn looking_away_ends_the_zoom() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(0.0, -7.0));
        seen(&mut pilot, &mut game);
        pilot.toggle(DISPLAY, SETTINGS);
        run(&mut pilot, &mut game, 60.0, 3.0);
        // Ein Stück nachrücken ist erlaubt.
        game.yaw += 8.0;
        let head = game.frame(0.016, Output::default());
        assert!(pilot.step(0.016, head, SETTINGS).0.zoom && pilot.at_display());
        game.yaw += 20.0;
        let head = game.frame(0.016, Output::default());
        assert!(!pilot.step(0.016, head, SETTINGS).0.zoom && !pilot.at_display());
    }

    #[test]
    fn after_saving_the_key_leads_back_to_the_road() {
        let (mut pilot, mut game) = (Pilot::default(), Game::new(-30.0, -17.0));
        seen(&mut pilot, &mut game);
        pilot.park();
        assert!(pilot.at_display());
        pilot.toggle(pilot.view().unwrap(), SETTINGS);
        assert_eq!(run(&mut pilot, &mut game, 60.0, 3.0).outcome, Some(Outcome::Home));
        assert!(game.yaw.abs() < 0.5 && (game.pitch + 7.0).abs() < 0.5);
    }

    #[test]
    fn without_zoom() {
        let off = Settings { zoom: false, ..SETTINGS };
        let mut pilot = Pilot::default();
        pilot.step(0.01, Some((0.0, 0.0)), off);
        pilot.toggle(View { yaw: 0.0, pitch: 0.0 }, off);
        for _ in 0..200 {
            assert!(!pilot.step(0.01, Some((0.0, 0.0)), off).0.zoom);
        }
        assert!(pilot.at_display());
    }
}
