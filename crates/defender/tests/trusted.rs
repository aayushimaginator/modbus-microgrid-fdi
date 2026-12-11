use attacker::BiasSpoof;
use defender::{Cusum, Error, Event, Kind, Trusted};
use nodes::Link;
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::RefCell;
use std::rc::Rc;

type Log = Rc<RefCell<Vec<Event>>>;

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

fn stack(sim: &Sim, spoofs: &[(u8, i16)]) -> Box<dyn Link> {
    let mut link: Box<dyn Link> = Box::new(sim.bank_handle());
    for &(unit, bias) in spoofs {
        link = Box::new(BiasSpoof::new(link, unit, bias));
    }
    link
}

fn rig(n: u8, trusted: u8, spoofs: &[(u8, i16)], sigma_hz: f64) -> (Sim, Log) {
    let mut sim = Sim::new(config(usize::from(n), sigma_hz)).expect("sim");
    let wire = Trusted::new(stack(&sim, spoofs), units(n), trusted, cusum()).expect("trusted");
    let log = wire.log();
    sim.set_wire(Box::new(wire));
    (sim, log)
}

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

fn late_worst(sim: &mut Sim, n: usize) -> f64 {
    let mut worst = 0.0f64;
    for _ in 0..100 {
        sim.tick().expect("tick");
        for i in 0..n {
            worst = worst.max(dev_mhz(sim, i).abs());
        }
    }
    worst
}

fn alarmed(log: &Log) -> Vec<u8> {
    let mut v: Vec<u8> = log
        .borrow()
        .iter()
        .filter(|e| matches!(e.kind, Kind::Alarm))
        .map(|e| e.unit)
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[test]
fn a_single_forged_value_is_flagged_fixed_and_logged() {
    let (mut sim, log) = rig(6, 6, &[(3, 60)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(alarmed(&log), vec![3]);
    assert!(late_worst(&mut sim, 6) <= 1.5);
    let gap = log
        .borrow()
        .iter()
        .find(|e| matches!(e.kind, Kind::Corrected))
        .map(|e| e.reading_mhz - e.reference_mhz)
        .expect("corrected event");
    assert!((50..=70).contains(&gap), "gap {gap}");
}

#[test]
fn five_of_six_colluders_are_resolved_by_the_trusted_unit() {
    let spoofs = [(1, 60), (2, 60), (3, 60), (4, 60), (5, 60)];
    let (mut sim, log) = rig(6, 6, &spoofs, 0.002);
    run(&mut sim, 2000);
    assert_eq!(alarmed(&log), vec![1, 2, 3, 4, 5]);
    assert!(late_worst(&mut sim, 6) <= 2.0);
}

#[test]
fn common_mode_bias_including_the_trusted_unit_is_the_blind_spot() {
    let spoofs = [(1, 60), (2, 60), (3, 60), (4, 60), (5, 60), (6, 60)];
    let (mut sim, log) = rig(6, 6, &spoofs, 0.002);
    run(&mut sim, 2000);
    assert!(alarmed(&log).is_empty());
    assert!(late_worst(&mut sim, 6) >= 50.0);
}

#[test]
fn a_forged_trusted_unit_drags_every_other_reading_with_it() {
    let (mut sim, log) = rig(6, 6, &[(6, 60)], 0.002);
    run(&mut sim, 2000);
    assert_eq!(alarmed(&log), vec![1, 2, 3, 4, 5]);
    assert!(late_worst(&mut sim, 6) >= 50.0);
}

#[test]
fn a_noisy_clean_grid_with_a_load_step_raises_nothing() {
    let (mut sim, log) = rig(6, 6, &[], 0.002);
    run(&mut sim, 100);
    sim.set_dispatch(0, -0.1).expect("dispatch");
    run(&mut sim, 2400);
    assert!(log.borrow().is_empty());
}

#[test]
fn the_trusted_defender_is_transparent_when_idle() {
    let mut plain = Sim::new(config(6, 0.0)).expect("sim");
    let (mut seen, _log) = rig(6, 6, &[], 0.0);
    for sim in [&mut plain, &mut seen] {
        run(sim, 100);
        sim.set_dispatch(0, -0.1).expect("dispatch");
        run(sim, 1900);
    }
    for i in 0..6 {
        assert_eq!(dev_mhz(&plain, i), dev_mhz(&seen, i));
        assert_eq!(plain.secondary_mhz(i), seen.secondary_mhz(i));
    }
}

#[test]
fn it_works_on_other_grid_sizes() {
    let (mut small, small_log) = rig(4, 4, &[(1, 60), (2, 60), (3, 60)], 0.002);
    run(&mut small, 2000);
    assert_eq!(alarmed(&small_log), vec![1, 2, 3]);
    assert!(late_worst(&mut small, 4) <= 2.0);
    let big_spoofs: Vec<(u8, i16)> = (1..=7).map(|u| (u, 60)).collect();
    let (mut big, big_log) = rig(8, 8, &big_spoofs, 0.002);
    run(&mut big, 2000);
    assert_eq!(alarmed(&big_log), (1..=7).collect::<Vec<u8>>());
    assert!(late_worst(&mut big, 8) <= 2.0);
}

#[test]
fn bad_configuration_is_rejected() {
    let sim = Sim::new(config(6, 0.0)).expect("sim");
    let outsider = Trusted::new(Box::new(sim.bank_handle()), units(6), 9, cusum());
    assert_eq!(outsider.err(), Some(Error::BadConfig));
    let alone = Trusted::new(Box::new(sim.bank_handle()), vec![1], 1, cusum());
    assert_eq!(alone.err(), Some(Error::BadConfig));
    let nobody = Trusted::new(Box::new(sim.bank_handle()), Vec::new(), 1, cusum());
    assert_eq!(nobody.err(), Some(Error::BadConfig));
    let never_clears = Cusum {
        clear_after: 0,
        ..cusum()
    };
    let bad_cusum = Trusted::new(Box::new(sim.bank_handle()), units(6), 6, never_clears);
    assert_eq!(bad_cusum.err(), Some(Error::BadConfig));
}
