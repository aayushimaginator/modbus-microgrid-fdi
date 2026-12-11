use attacker::{Clock, Collusion, Ramp, Replay, Stealth};
use defender::{Cusum, Defender, Event, Gains, Kind, Model, Observer, PowerKind, Residual};
use nodes::Link;
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const POLL: usize = 10;
const N: usize = 6;

type Log = Rc<RefCell<Vec<Event>>>;

fn complete(n: usize, b: f64) -> Vec<Vec<f64>> {
    (0..n)
        .map(|i| (0..n).map(|j| if i == j { 0.0 } else { b }).collect())
        .collect()
}

fn config(sigma_hz: f64) -> Config {
    Config {
        grid: Grid::new(complete(N, 10.0), vec![0.0191; N], vec![0.0637; N]).expect("grid"),
        dispatch: vec![0.0; N],
        dt: 0.01,
        poll_every: POLL,
        ki: 0.8,
        limit_hz: 1.5,
        sigma_hz,
        sigma_p: 0.0,
        seed: 1,
    }
}

fn units() -> Vec<u8> {
    (1..=6).collect()
}

fn cusum() -> Cusum {
    Cusum {
        drift_mhz: 8.0,
        threshold_mhz: 60.0,
        clear_after: 10,
    }
}

fn dev_mhz(sim: &Sim, i: usize) -> f64 {
    1000.0 * (freq_hz(sim.state().omega[i]) - NOMINAL_HZ)
}

struct Rig {
    sim: Sim,
    clock: Clock,
    tick: usize,
    log: Log,
}

impl Rig {
    fn new(sigma_hz: f64, attack: impl FnOnce(Box<dyn Link>, &Clock) -> Box<dyn Link>) -> Rig {
        let mut sim = Sim::new(config(sigma_hz)).expect("sim");
        let clock: Clock = Rc::new(Cell::new(0));
        let attacked = attack(Box::new(sim.bank_handle()), &clock);
        let defender = Defender::median(attacked, units(), cusum());
        let log = defender.log();
        sim.set_wire(Box::new(defender));
        Rig {
            sim,
            clock,
            tick: 0,
            log,
        }
    }

    fn step(&mut self) {
        self.clock.set(self.tick / POLL);
        self.sim.tick().expect("tick");
        self.tick += 1;
    }

    fn run(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step();
        }
    }

    fn late_worst(&mut self) -> f64 {
        let mut worst = 0.0f64;
        for _ in 0..100 {
            self.step();
            for i in 0..N {
                worst = worst.max(dev_mhz(&self.sim, i).abs());
            }
        }
        worst
    }

    fn late_mean(&mut self) -> f64 {
        let mut sum = 0.0;
        for _ in 0..100 {
            self.step();
            sum += dev_mhz(&self.sim, 0);
        }
        sum / 100.0
    }

    fn alarmed(&self) -> Vec<u8> {
        let mut v: Vec<u8> = self
            .log
            .borrow()
            .iter()
            .filter(|e| matches!(e.kind, Kind::Alarm))
            .map(|e| e.unit)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    fn first_alarm(&self) -> Option<usize> {
        self.log
            .borrow()
            .iter()
            .filter(|e| matches!(e.kind, Kind::Alarm))
            .map(|e| e.cycle)
            .min()
    }
}

fn peak_gap(a: &mut Rig, b: &mut Rig, ticks: usize) -> f64 {
    let mut worst = 0.0f64;
    for _ in 0..ticks {
        a.step();
        b.step();
        for i in 0..N {
            worst = worst.max((dev_mhz(&a.sim, i) - dev_mhz(&b.sim, i)).abs());
        }
    }
    worst
}

fn honest(inner: Box<dyn Link>, _clock: &Clock) -> Box<dyn Link> {
    inner
}

fn colluding(unit_list: Vec<u8>, bias: i16) -> impl FnOnce(Box<dyn Link>, &Clock) -> Box<dyn Link> {
    move |inner, _clock| Box::new(Collusion::new(inner, unit_list, bias))
}

#[test]
fn replay_is_caught_by_the_median_defender_soon_after_it_starts() {
    let mut rig = Rig::new(0.002, |inner, clock| {
        Box::new(Replay::new(inner, 3, Rc::clone(clock), 3, 20))
    });
    rig.sim.set_dispatch(0, -0.1).expect("dispatch");
    rig.run(3000);
    assert_eq!(rig.alarmed(), vec![3]);
    let first = rig.first_alarm().expect("alarm");
    assert!((20..=60).contains(&first), "first {first}");
}

#[test]
fn replay_error_stays_small_under_the_median_defender() {
    let mut hit = Rig::new(0.002, |inner, clock| {
        Box::new(Replay::new(inner, 3, Rc::clone(clock), 3, 20))
    });
    let mut twin = Rig::new(0.002, honest);
    hit.sim.set_dispatch(0, -0.1).expect("dispatch");
    twin.sim.set_dispatch(0, -0.1).expect("dispatch");
    let gap = peak_gap(&mut hit, &mut twin, 3000);
    assert!(gap <= 4.0, "gap {gap}");
}

#[test]
fn a_slow_ramp_is_caught_only_once_it_is_visible_and_stays_small() {
    let mut hit = Rig::new(0.002, |inner, clock| {
        Box::new(Ramp::new(inner, 3, Rc::clone(clock), 0, 10, 1, 60))
    });
    let mut twin = Rig::new(0.002, honest);
    let gap = peak_gap(&mut hit, &mut twin, 3000);
    assert_eq!(hit.alarmed(), vec![3]);
    let first = hit.first_alarm().expect("alarm");
    assert!((80..=200).contains(&first), "first {first}");
    assert!(gap <= 4.0, "gap {gap}");
}

#[test]
fn a_fast_ramp_is_caught_earlier_than_a_slow_one() {
    let mut fast = Rig::new(0.002, |inner, clock| {
        Box::new(Ramp::new(inner, 3, Rc::clone(clock), 0, 2, 1, 60))
    });
    let mut slow = Rig::new(0.002, |inner, clock| {
        Box::new(Ramp::new(inner, 3, Rc::clone(clock), 0, 10, 1, 60))
    });
    fast.run(3000);
    slow.run(3000);
    let f = fast.first_alarm().expect("fast alarm");
    let s = slow.first_alarm().expect("slow alarm");
    assert!(f < s, "fast {f} slow {s}");
}

#[test]
fn a_stealth_bias_below_the_drift_is_never_seen_by_the_median_defender() {
    let mut rig = Rig::new(0.002, |inner, clock| {
        Box::new(Stealth::new(inner, 3, Rc::clone(clock), 50, 8, 2))
    });
    rig.run(3000);
    assert!(rig.alarmed().is_empty());
    let mean = rig.late_mean();
    assert!((-1.4..=-0.6).contains(&mean), "mean {mean}");
}

#[test]
fn the_power_observer_sees_the_stealth_bias_the_median_defender_misses() {
    let mut sim = Sim::new(config(0.002)).expect("sim");
    let clock: Clock = Rc::new(Cell::new(0));
    let stealth = Stealth::new(Box::new(sim.bank_handle()), 3, Rc::clone(&clock), 50, 8, 2);
    let model = Model {
        b: complete(N, 10.0),
        m: vec![0.0191; N],
        d: vec![0.0637; N],
        dt: 0.01,
        poll_every: POLL,
    };
    let gains = Gains {
        kw: 1.0,
        kd: 0.067,
        kq: 0.03,
    };
    let cfg = Residual {
        drift_mpu: 100.0,
        threshold_mpu: 400.0,
        clear_after: 40,
    };
    let observer = Observer::new(Box::new(stealth), units(), model, gains, cfg).expect("observer");
    let log = observer.log();
    let defender = Defender::median(Box::new(observer), units(), cusum());
    let median_log = defender.log();
    sim.set_wire(Box::new(defender));
    for t in 0..6000 {
        clock.set(t / POLL);
        sim.tick().expect("tick");
    }
    let power: Vec<usize> = log
        .borrow()
        .iter()
        .filter(|e| e.kind == PowerKind::Alarm)
        .map(|e| e.cycle)
        .collect();
    let first = power.first().copied().expect("power alarm");
    assert!(first <= 450, "first {first}");
    assert!(
        median_log
            .borrow()
            .iter()
            .all(|e| !matches!(e.kind, Kind::Alarm))
    );
}

#[test]
fn two_colluders_are_attributed_and_fixed() {
    let mut rig = Rig::new(0.002, colluding(vec![1, 2], 60));
    rig.run(2000);
    assert_eq!(rig.alarmed(), vec![1, 2]);
    assert!(rig.late_worst() <= 2.0);
}

#[test]
fn three_of_six_colluders_make_the_median_flag_everyone_and_fix_nothing() {
    let mut rig = Rig::new(0.002, colluding(vec![1, 2, 3], 60));
    rig.run(2000);
    assert_eq!(rig.alarmed(), vec![1, 2, 3, 4, 5, 6]);
    assert!(rig.late_worst() >= 25.0);
}

#[test]
fn four_of_six_colluders_get_the_honest_minority_flagged_and_it_gets_worse() {
    let mut rig = Rig::new(0.002, colluding(vec![1, 2, 3, 4], 60));
    rig.run(2000);
    assert_eq!(rig.alarmed(), vec![5, 6]);
    assert!(rig.late_worst() >= 50.0);
}

#[test]
fn common_mode_bias_on_every_unit_is_invisible_to_the_median_defender() {
    let mut rig = Rig::new(0.002, colluding(vec![1, 2, 3, 4, 5, 6], 60));
    rig.run(2000);
    assert!(rig.alarmed().is_empty());
    let worst = rig.late_worst();
    assert!((58.0..=62.0).contains(&worst), "worst {worst}");
}
