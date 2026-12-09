use attacker::BiasSpoof;
use defender::{Cusum, Defender, Event, Kind};
use nodes::{Bank, Link};
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn complete(n: usize, b: f64) -> Vec<Vec<f64>> {
    (0..n)
        .map(|i| (0..n).map(|j| if i == j { 0.0 } else { b }).collect())
        .collect()
}

fn config(n: usize, sigma_hz: f64) -> Config {
    Config {
        grid: Grid::new(complete(n, 10.0), vec![0.0191; n], vec![0.0637; n]).expect("grid"),
        dispatch: vec![0.0; n],
        dt: 0.01,
        poll_every: 10,
        ki: 0.8,
        limit_hz: 1.5,
        sigma_hz,
        sigma_p: 0.0,
        seed: 1,
    }
}

fn dev_mhz(sim: &Sim, i: usize) -> f64 {
    1000.0 * (freq_hz(sim.state().omega[i]) - NOMINAL_HZ)
}

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

fn cusum() -> Cusum {
    Cusum {
        drift_mhz: 8.0,
        threshold_mhz: 60.0,
        clear_after: 10,
    }
}

fn units(n: u8) -> Vec<u8> {
    (1..=n).collect()
}

fn guarded(n: u8, target: u8, bias: i16, sigma_hz: f64) -> (Sim, Rc<RefCell<Vec<Event>>>) {
    let mut sim = Sim::new(config(usize::from(n), sigma_hz)).expect("sim");
    let spoof = BiasSpoof::new(Box::new(sim.bank_handle()), target, bias);
    let defender = Defender::median(Box::new(spoof), units(n), cusum());
    let log = defender.log();
    sim.set_wire(Box::new(defender));
    (sim, log)
}

struct Gate {
    spoof: BiasSpoof,
    bank: Rc<RefCell<Bank>>,
    on: Rc<Cell<bool>>,
}

impl Link for Gate {
    fn exchange(&mut self, req: &[u8]) -> Option<Vec<u8>> {
        if self.on.get() {
            self.spoof.exchange(req)
        } else {
            self.bank.exchange(req)
        }
    }
}

fn alarm_units(log: &Rc<RefCell<Vec<Event>>>) -> Vec<u8> {
    log.borrow()
        .iter()
        .filter(|e| e.kind == Kind::Alarm)
        .map(|e| e.unit)
        .collect()
}

#[test]
fn clean_grid_raises_nothing_and_changes_nothing() {
    let mut plain_cfg = config(6, 0.002);
    plain_cfg.dispatch[0] = -0.1;
    let mut guard_cfg = config(6, 0.002);
    guard_cfg.dispatch[0] = -0.1;
    let mut plain = Sim::new(plain_cfg).expect("sim");
    let mut watched = Sim::new(guard_cfg).expect("sim");
    let defender = Defender::median(Box::new(watched.bank_handle()), units(6), cusum());
    let log = defender.log();
    watched.set_wire(Box::new(defender));
    run(&mut plain, 3000);
    run(&mut watched, 3000);
    assert!(log.borrow().is_empty(), "false alarms: {:?}", log.borrow());
    assert_eq!(plain.state(), watched.state());
}

#[test]
fn bias_is_attributed_to_the_right_unit_on_the_first_poll() {
    let (mut sim, log) = guarded(6, 3, 200, 0.0);
    run(&mut sim, 100);
    let events = log.borrow();
    let first = events
        .iter()
        .find(|e| e.kind == Kind::Alarm)
        .expect("alarm");
    assert_eq!(first.unit, 3);
    assert_eq!(first.cycle, 0);
    assert!(events.iter().all(|e| e.unit == 3));
}

#[test]
fn master_never_sees_the_forged_reading() {
    let (mut sim, _log) = guarded(6, 3, 200, 0.0);
    run(&mut sim, 1);
    let report = sim.last_report().expect("report");
    let seen = report.readings[2].expect("reading");
    assert!(seen.abs() <= 1, "master saw {seen}");
}

#[test]
fn true_frequency_stays_near_nominal_under_attack() {
    let (mut sim, _log) = guarded(6, 3, 200, 0.0);
    run(&mut sim, 4000);
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!(d.abs() < 2.0, "node {i} at {d} mHz");
    }
}

#[test]
fn attribution_holds_for_every_target_and_grid_size() {
    for n in [4u8, 6, 8] {
        for target in 1..=n {
            let (mut sim, log) = guarded(n, target, 200, 0.0);
            run(&mut sim, 100);
            assert_eq!(alarm_units(&log), vec![target], "n={n} target={target}");
        }
    }
}

#[test]
fn attribution_survives_a_load_step_and_sensor_noise() {
    let mut cfg = config(6, 0.002);
    cfg.dispatch[0] = -0.1;
    let mut sim = Sim::new(cfg).expect("sim");
    let spoof = BiasSpoof::new(Box::new(sim.bank_handle()), 3, 200);
    let defender = Defender::median(Box::new(spoof), units(6), cusum());
    let log = defender.log();
    sim.set_wire(Box::new(defender));
    run(&mut sim, 3000);
    assert_eq!(alarm_units(&log), vec![3]);
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!(d.abs() < 3.0, "node {i} at {d} mHz");
    }
}

#[test]
fn detection_delay_follows_threshold_over_excess() {
    let (mut sim, log) = guarded(6, 3, 20, 0.0);
    run(&mut sim, 300);
    let events = log.borrow();
    let first = events
        .iter()
        .find(|e| e.kind == Kind::Alarm)
        .expect("alarm");
    assert!(
        (4..=6).contains(&first.cycle),
        "alarm at cycle {}",
        first.cycle
    );
}

#[test]
fn bias_below_the_drift_is_never_flagged() {
    let (mut sim, log) = guarded(6, 3, 6, 0.0);
    run(&mut sim, 4000);
    assert!(log.borrow().is_empty());
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!((-1.5..-0.5).contains(&d), "node {i} at {d} mHz");
    }
}

#[test]
fn alarm_clears_after_the_attack_ends() {
    let mut sim = Sim::new(config(6, 0.0)).expect("sim");
    let on = Rc::new(Cell::new(true));
    let gate = Gate {
        spoof: BiasSpoof::new(Box::new(sim.bank_handle()), 3, 200),
        bank: sim.bank_handle(),
        on: Rc::clone(&on),
    };
    let defender = Defender::median(Box::new(gate), units(6), cusum());
    let log = defender.log();
    sim.set_wire(Box::new(defender));
    run(&mut sim, 500);
    on.set(false);
    run(&mut sim, 500);
    let events = log.borrow();
    let count = |k: Kind| events.iter().filter(|e| e.kind == k).count();
    assert_eq!(count(Kind::Alarm), 1);
    assert_eq!(count(Kind::Cleared), 1);
    let cleared = events
        .iter()
        .position(|e| e.kind == Kind::Cleared)
        .expect("cleared");
    assert!(events[cleared..].iter().all(|e| e.kind != Kind::Corrected));
    assert!(events.iter().all(|e| e.unit == 3));
}
