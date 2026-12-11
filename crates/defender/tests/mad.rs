use attacker::BiasSpoof;
use defender::{Error, Event, Kind, Mad};
use nodes::Link;
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::RefCell;
use std::rc::Rc;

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

fn units() -> Vec<u8> {
    (1..=6).collect()
}

fn stack(sim: &Sim, spoofs: &[(u8, i16)]) -> Box<dyn Link> {
    let mut link: Box<dyn Link> = Box::new(sim.bank_handle());
    for &(unit, bias) in spoofs {
        link = Box::new(BiasSpoof::new(link, unit, bias));
    }
    link
}

fn rig(spoofs: &[(u8, i16)], sigma_hz: f64) -> (Sim, Log) {
    let mut sim = Sim::new(config(sigma_hz)).expect("sim");
    let wire = Mad::new(stack(&sim, spoofs), units(), 4.0, 10.0).expect("mad");
    let log = wire.log();
    sim.set_wire(Box::new(wire));
    (sim, log)
}

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

fn late_worst(sim: &mut Sim) -> f64 {
    let mut worst = 0.0f64;
    for _ in 0..100 {
        sim.tick().expect("tick");
        for i in 0..N {
            worst = worst.max(dev_mhz(sim, i).abs());
        }
    }
    worst
}

fn corrected_units(log: &Log) -> Vec<u8> {
    let mut v: Vec<u8> = log
        .borrow()
        .iter()
        .filter(|e| matches!(e.kind, Kind::Corrected))
        .map(|e| e.unit)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

fn corrections(log: &Log) -> usize {
    log.borrow()
        .iter()
        .filter(|e| matches!(e.kind, Kind::Corrected))
        .count()
}

fn only_corrections(log: &Log) -> bool {
    log.borrow()
        .iter()
        .all(|e| matches!(e.kind, Kind::Corrected))
}

#[test]
fn a_large_single_forgery_is_corrected_every_cycle_and_logged() {
    let (mut sim, log) = rig(&[(3, 60)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(corrected_units(&log), vec![3]);
    assert!(corrections(&log) >= 150, "count {}", corrections(&log));
    assert!(only_corrections(&log));
    assert!(late_worst(&mut sim) <= 1.5);
    let gap = log
        .borrow()
        .iter()
        .find(|e| matches!(e.kind, Kind::Corrected))
        .map(|e| e.reading_mhz - e.reference_mhz)
        .expect("corrected event");
    assert!((50..=70).contains(&gap), "gap {gap}");
}

#[test]
fn a_bias_below_k_times_the_floor_slips_through_the_filter() {
    let (mut sim, log) = rig(&[(3, 20)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(corrections(&log), 0);
    let worst = late_worst(&mut sim);
    assert!((2.0..=5.5).contains(&worst), "worst {worst}");
}

#[test]
fn two_colluders_are_corrected() {
    let (mut sim, log) = rig(&[(1, 60), (2, 60)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(corrected_units(&log), vec![1, 2]);
    assert!(late_worst(&mut sim) <= 2.0);
}

#[test]
fn three_of_six_colluders_defeat_the_filter() {
    let (mut sim, log) = rig(&[(1, 60), (2, 60), (3, 60)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(corrections(&log), 0);
    assert!(late_worst(&mut sim) >= 25.0);
}

#[test]
fn four_of_six_colluders_get_the_honest_minority_corrected_instead() {
    let (mut sim, log) = rig(&[(1, 60), (2, 60), (3, 60), (4, 60)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(corrected_units(&log), vec![5, 6]);
    assert!(late_worst(&mut sim) >= 50.0);
}

#[test]
fn a_large_clean_load_step_is_not_corrected() {
    let (mut sim, log) = rig(&[], 0.002);
    run(&mut sim, 100);
    sim.set_dispatch(0, -0.3).expect("dispatch");
    run(&mut sim, 2400);
    assert!(log.borrow().is_empty());
}

#[test]
fn the_filter_is_transparent_when_idle() {
    let mut plain = Sim::new(config(0.0)).expect("sim");
    let (mut seen, _log) = rig(&[], 0.0);
    for sim in [&mut plain, &mut seen] {
        run(sim, 100);
        sim.set_dispatch(0, -0.1).expect("dispatch");
        run(sim, 1900);
    }
    for i in 0..N {
        assert_eq!(dev_mhz(&plain, i), dev_mhz(&seen, i));
        assert_eq!(plain.secondary_mhz(i), seen.secondary_mhz(i));
    }
}

#[test]
fn bad_configuration_is_rejected() {
    let sim = Sim::new(config(0.0)).expect("sim");
    let make = |units: Vec<u8>, k: f64, floor: f64| {
        Mad::new(Box::new(sim.bank_handle()), units, k, floor).err()
    };
    assert_eq!(make(Vec::new(), 4.0, 10.0), Some(Error::BadConfig));
    assert_eq!(make(units(), 0.0, 10.0), Some(Error::BadConfig));
    assert_eq!(make(units(), -1.0, 10.0), Some(Error::BadConfig));
    assert_eq!(make(units(), 4.0, 0.0), Some(Error::BadConfig));
    assert_eq!(make(units(), f64::NAN, 10.0), Some(Error::BadConfig));
}
