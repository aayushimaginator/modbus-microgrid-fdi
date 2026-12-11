use attacker::BiasSpoof;
use defender::{Cusum, Defender, Error, Gains, Model, Observer, PowerEvent, PowerKind, Residual};
use nodes::{Bank, Link};
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type Log = Rc<RefCell<Vec<PowerEvent>>>;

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

fn model(n: usize, kb: f64, km: f64, kd: f64) -> Model {
    Model {
        b: complete(n, 10.0 * kb),
        m: vec![0.0191 * km; n],
        d: vec![0.0637 * kd; n],
        dt: 0.01,
        poll_every: 10,
    }
}

fn gains() -> Gains {
    Gains {
        kw: 1.0,
        kd: 0.067,
        kq: 0.03,
    }
}

fn residual() -> Residual {
    Residual {
        drift_mpu: 100.0,
        threshold_mpu: 400.0,
        clear_after: 40,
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

fn stack(sim: &Sim, spoofs: &[(u8, i16)]) -> Box<dyn Link> {
    let mut link: Box<dyn Link> = Box::new(sim.bank_handle());
    for &(unit, bias) in spoofs {
        link = Box::new(BiasSpoof::new(link, unit, bias));
    }
    link
}

fn watched(n: u8, spoofs: &[(u8, i16)], sigma_hz: f64, m: Model) -> (Sim, Log) {
    let mut sim = Sim::new(config(usize::from(n), sigma_hz)).expect("sim");
    let observer =
        Observer::new(stack(&sim, spoofs), units(n), m, gains(), residual()).expect("observer");
    let log = observer.log();
    sim.set_wire(Box::new(observer));
    (sim, log)
}

fn stacked(n: u8, spoofs: &[(u8, i16)], sigma_hz: f64) -> (Sim, Log) {
    let mut sim = Sim::new(config(usize::from(n), sigma_hz)).expect("sim");
    let observer = Observer::new(
        stack(&sim, spoofs),
        units(n),
        model(usize::from(n), 1.0, 1.0, 1.0),
        gains(),
        residual(),
    )
    .expect("observer");
    let log = observer.log();
    let defender = Defender::median(Box::new(observer), units(n), cusum());
    sim.set_wire(Box::new(defender));
    (sim, log)
}

fn alarms(log: &Log) -> Vec<usize> {
    log.borrow()
        .iter()
        .filter(|e| e.kind == PowerKind::Alarm)
        .map(|e| e.cycle)
        .collect()
}

fn first_alarm(log: &Log) -> Option<usize> {
    alarms(log).first().copied()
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

#[test]
fn clean_grid_with_noise_and_a_load_step_raises_nothing() {
    let (mut sim, log) = watched(6, &[], 0.002, model(6, 1.0, 1.0, 1.0));
    run(&mut sim, 100);
    sim.set_dispatch(0, -0.1).expect("dispatch");
    run(&mut sim, 2000);
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
}

#[test]
fn observer_is_transparent_to_the_master() {
    let mut plain = Sim::new(config(6, 0.0)).expect("sim");
    let wire = stack(&plain, &[(3, 20)]);
    plain.set_wire(wire);
    let (mut seen, _log) = watched(6, &[(3, 20)], 0.0, model(6, 1.0, 1.0, 1.0));
    run(&mut plain, 1000);
    run(&mut seen, 1000);
    for i in 0..6 {
        assert_eq!(dev_mhz(&plain, i), dev_mhz(&seen, i));
        assert_eq!(plain.secondary_mhz(i), seen.secondary_mhz(i));
    }
}

#[test]
fn bias_is_alarmed_once_and_within_a_few_seconds() {
    let (mut sim, log) = watched(6, &[(3, 20)], 0.002, model(6, 1.0, 1.0, 1.0));
    run(&mut sim, 1500);
    let a = alarms(&log);
    assert_eq!(a.len(), 1, "{:?}", log.borrow());
    assert!(a[0] <= 30, "{a:?}");
}

#[test]
fn bigger_bias_is_alarmed_no_later_than_a_smaller_one() {
    let (mut small, small_log) = watched(6, &[(3, 15)], 0.0, model(6, 1.0, 1.0, 1.0));
    let (mut big, big_log) = watched(6, &[(3, 60)], 0.0, model(6, 1.0, 1.0, 1.0));
    run(&mut small, 2000);
    run(&mut big, 2000);
    let s = first_alarm(&small_log).expect("small bias alarmed");
    let b = first_alarm(&big_log).expect("big bias alarmed");
    assert!(b <= s, "big {b} small {s}");
}

#[test]
fn bias_below_the_stealth_floor_is_never_alarmed() {
    let (mut sim, log) = watched(6, &[(3, 2)], 0.002, model(6, 1.0, 1.0, 1.0));
    run(&mut sim, 2000);
    assert!(alarms(&log).is_empty(), "{:?}", log.borrow());
}

#[test]
fn benign_model_error_neither_false_alarms_nor_blinds() {
    let (mut clean, clean_log) = watched(6, &[], 0.002, model(6, 0.9, 1.1, 0.9));
    run(&mut clean, 100);
    clean.set_dispatch(0, -0.1).expect("dispatch");
    run(&mut clean, 2000);
    assert!(clean_log.borrow().is_empty(), "{:?}", clean_log.borrow());

    let (mut hit, hit_log) = watched(6, &[(3, 20)], 0.002, model(6, 0.9, 1.1, 0.9));
    run(&mut hit, 1500);
    let first = first_alarm(&hit_log).expect("attack alarmed");
    assert!(first <= 30, "{first}");
}

#[test]
fn collusion_of_four_nodes_is_alarmed_where_the_median_is_fooled() {
    let spoofs = [(1, 60), (2, 60), (3, 60), (4, 60)];
    let (mut sim, log) = watched(6, &spoofs, 0.0, model(6, 1.0, 1.0, 1.0));
    run(&mut sim, 2000);
    let first = first_alarm(&log).expect("collusion alarmed");
    assert!(first <= 40, "{first}");
}

#[test]
fn common_mode_bias_on_every_node_is_the_documented_blind_spot() {
    let spoofs = [(1, 60), (2, 60), (3, 60), (4, 60), (5, 60), (6, 60)];
    let (mut sim, log) = watched(6, &spoofs, 0.0, model(6, 1.0, 1.0, 1.0));
    run(&mut sim, 2000);
    assert!(alarms(&log).is_empty(), "{:?}", log.borrow());
}

#[test]
fn alarm_clears_after_the_attack_ends() {
    let n = 6u8;
    let mut sim = Sim::new(config(usize::from(n), 0.0)).expect("sim");
    let on = Rc::new(Cell::new(true));
    let gate = Gate {
        spoof: BiasSpoof::new(Box::new(sim.bank_handle()), 3, 30),
        bank: sim.bank_handle(),
        on: Rc::clone(&on),
    };
    let observer = Observer::new(
        Box::new(gate),
        units(n),
        model(usize::from(n), 1.0, 1.0, 1.0),
        gains(),
        residual(),
    )
    .expect("observer");
    let log = observer.log();
    sim.set_wire(Box::new(observer));
    run(&mut sim, 1500);
    assert_eq!(alarms(&log).len(), 1, "{:?}", log.borrow());
    on.set(false);
    run(&mut sim, 3500);
    let last = log.borrow().last().map(|e| e.kind);
    assert_eq!(last, Some(PowerKind::Cleared));
}

#[test]
fn detection_holds_on_four_and_eight_node_grids() {
    for n in [4u8, 8u8] {
        let (mut sim, log) = watched(n, &[(2, 40)], 0.002, model(usize::from(n), 1.0, 1.0, 1.0));
        run(&mut sim, 2000);
        let first = first_alarm(&log).expect("alarmed");
        assert!(first <= 60, "n {n} first {first}");
    }
}

#[test]
fn stacked_under_the_median_defender_a_clean_run_raises_nothing() {
    let (mut sim, log) = stacked(6, &[], 0.002);
    run(&mut sim, 100);
    sim.set_dispatch(0, -0.1).expect("dispatch");
    run(&mut sim, 2000);
    assert!(log.borrow().is_empty(), "{:?}", log.borrow());
}

#[test]
fn stacked_under_the_median_defender_the_observer_still_steps_once_per_poll() {
    let (mut sim, log) = stacked(6, &[(3, 20)], 0.002);
    run(&mut sim, 2500);
    let a = alarms(&log);
    assert_eq!(a.len(), 1, "{:?}", log.borrow());
    assert!((3..=30).contains(&a[0]), "{a:?}");
}

#[test]
fn mismatched_model_is_rejected() {
    let sim = Sim::new(config(6, 0.0)).expect("sim");
    let bad = Model {
        b: complete(5, 10.0),
        ..model(6, 1.0, 1.0, 1.0)
    };
    let made = Observer::new(
        Box::new(sim.bank_handle()),
        units(6),
        bad,
        gains(),
        residual(),
    );
    assert_eq!(made.err(), Some(Error::BadConfig));
}
