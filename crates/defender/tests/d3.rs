use attacker::BiasSpoof;
use defender::{
    Cusum, Defender, Error, Event, Fusion, FusionConfig, FusionEvent, FusionKind, Gains, Kind,
    Model, Policy, PowerEvent, PowerKind, Residual,
};
use nodes::{Bank, Link};
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const N: usize = 6;

type FusionLog = Rc<RefCell<Vec<FusionEvent>>>;
type MedianLog = Rc<RefCell<Vec<Event>>>;
type PowerLog = Rc<RefCell<Vec<PowerEvent>>>;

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

fn cusum() -> Cusum {
    Cusum {
        drift_mhz: 8.0,
        threshold_mhz: 60.0,
        clear_after: 10,
    }
}

fn model() -> Model {
    Model {
        b: complete(N, 10.0),
        m: vec![0.0191; N],
        d: vec![0.0637; N],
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

fn fusion_cfg(policy: Policy, rollback_cycles: usize) -> FusionConfig {
    FusionConfig {
        cusum: cusum(),
        model: model(),
        gains: gains(),
        residual: residual(),
        rollback_cycles,
        policy,
    }
}

fn stack(sim: &Sim, spoofs: &[(u8, i16)]) -> Box<dyn Link> {
    let mut link: Box<dyn Link> = Box::new(sim.bank_handle());
    for &(unit, bias) in spoofs {
        link = Box::new(BiasSpoof::new(link, unit, bias));
    }
    link
}

struct Gate {
    attacked: Box<dyn Link>,
    bank: Rc<RefCell<Bank>>,
    on: Rc<Cell<bool>>,
}

impl Link for Gate {
    fn exchange(&mut self, req: &[u8]) -> Option<Vec<u8>> {
        if self.on.get() {
            self.attacked.exchange(req)
        } else {
            self.bank.exchange(req)
        }
    }
}

struct Fused {
    sim: Sim,
    log: FusionLog,
    median: MedianLog,
    power: PowerLog,
}

fn fused_over(sim: Sim, inner: Box<dyn Link>, policy: Policy) -> Fused {
    let mut sim = sim;
    let fusion = Fusion::new(inner, units(), fusion_cfg(policy, 100)).expect("fusion");
    let log = fusion.log();
    let median = fusion.median_log();
    let power = fusion.power_log();
    sim.set_wire(Box::new(fusion));
    Fused {
        sim,
        log,
        median,
        power,
    }
}

fn fused(spoofs: &[(u8, i16)], sigma_hz: f64, policy: Policy) -> Fused {
    let sim = Sim::new(config(sigma_hz)).expect("sim");
    let inner = stack(&sim, spoofs);
    fused_over(sim, inner, policy)
}

fn median_only(spoofs: &[(u8, i16)], sigma_hz: f64) -> Sim {
    let mut sim = Sim::new(config(sigma_hz)).expect("sim");
    let defender = Defender::median(stack(&sim, spoofs), units(), cusum());
    sim.set_wire(Box::new(defender));
    sim
}

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

fn run_with_step(sim: &mut Sim, ticks: usize, step_at: usize, p: f64) {
    for t in 0..ticks {
        if t == step_at {
            sim.set_dispatch(0, p).expect("dispatch");
        }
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

fn median_alarms(log: &MedianLog) -> Vec<u8> {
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

fn power_alarms(log: &PowerLog) -> usize {
    log.borrow()
        .iter()
        .filter(|e| e.kind == PowerKind::Alarm)
        .count()
}

fn first_failsafe(log: &FusionLog) -> Option<FusionEvent> {
    log.borrow()
        .iter()
        .find(|e| e.kind == FusionKind::FailSafe)
        .copied()
}

fn every_secondary_is(sim: &Sim, value: i16) -> bool {
    (0..N).all(|i| sim.secondary_mhz(i) == Some(value))
}

#[test]
fn fusion_is_transparent_when_nothing_is_wrong() {
    let mut plain = Sim::new(config(0.0)).expect("sim");
    let mut rig = fused(&[], 0.0, Policy::TrustMinority);
    run_with_step(&mut plain, 2000, 100, -0.1);
    run_with_step(&mut rig.sim, 2000, 100, -0.1);
    for i in 0..N {
        assert_eq!(dev_mhz(&plain, i), dev_mhz(&rig.sim, i));
        assert_eq!(plain.secondary_mhz(i), rig.sim.secondary_mhz(i));
    }
    assert!(rig.log.borrow().is_empty());
}

#[test]
fn a_noisy_clean_grid_with_a_load_step_leaves_every_log_empty() {
    let mut rig = fused(&[], 0.002, Policy::TrustMinority);
    run_with_step(&mut rig.sim, 2500, 100, -0.1);
    assert!(rig.log.borrow().is_empty());
    assert!(rig.median.borrow().is_empty());
    assert!(rig.power.borrow().is_empty());
}

#[test]
fn a_single_forged_value_is_fixed_by_the_median_layer_alone() {
    let mut rig = fused(&[(3, 60)], 0.002, Policy::TrustMinority);
    run(&mut rig.sim, 2000);
    assert_eq!(median_alarms(&rig.median), vec![3]);
    assert!(rig.log.borrow().is_empty());
    assert!(late_worst(&mut rig.sim) <= 2.0);
}

#[test]
fn three_of_six_colluders_trip_the_failsafe_and_hold_the_grid() {
    let spoofs = [(1, 60), (2, 60), (3, 60)];
    let mut rig = fused(&spoofs, 0.002, Policy::TrustMinority);
    run(&mut rig.sim, 2000);
    let event = first_failsafe(&rig.log).expect("failsafe");
    assert!(event.cycle <= 15, "cycle {}", event.cycle);
    assert!(event.held_mhz.abs() <= 10, "held {}", event.held_mhz);
    assert!(every_secondary_is(&rig.sim, event.held_mhz));
    assert!(late_worst(&mut rig.sim) <= 5.0);
    let mut plain = median_only(&spoofs, 0.002);
    run(&mut plain, 2000);
    assert!(late_worst(&mut plain) >= 25.0);
}

#[test]
fn trust_minority_does_not_fail_safe_when_the_median_flags_the_honest_minority() {
    let spoofs = [(1, 60), (2, 60), (3, 60), (4, 60)];
    let mut rig = fused(&spoofs, 0.002, Policy::TrustMinority);
    run(&mut rig.sim, 2000);
    assert_eq!(median_alarms(&rig.median), vec![5, 6]);
    assert!(power_alarms(&rig.power) >= 1);
    assert!(rig.log.borrow().is_empty());
    assert!(late_worst(&mut rig.sim) >= 50.0);
}

#[test]
fn conservative_policy_fails_safe_at_four_of_six() {
    let spoofs = [(1, 60), (2, 60), (3, 60), (4, 60)];
    let mut rig = fused(&spoofs, 0.002, Policy::Conservative);
    run(&mut rig.sim, 2000);
    let event = first_failsafe(&rig.log).expect("failsafe");
    assert!(event.cycle <= 15, "cycle {}", event.cycle);
    assert!(late_worst(&mut rig.sim) <= 6.0);
}

#[test]
fn conservative_policy_fails_safe_even_on_a_single_forged_value() {
    let mut rig = fused(&[(3, 60)], 0.002, Policy::Conservative);
    run(&mut rig.sim, 2000);
    assert!(first_failsafe(&rig.log).is_some());
    assert!(late_worst(&mut rig.sim) <= 3.0);
}

#[test]
fn failsafe_releases_without_a_kick_when_the_attack_stops() {
    let sim = Sim::new(config(0.0)).expect("sim");
    let on = Rc::new(Cell::new(true));
    let gate = Gate {
        attacked: stack(&sim, &[(1, 60), (2, 60), (3, 60)]),
        bank: sim.bank_handle(),
        on: Rc::clone(&on),
    };
    let mut rig = fused_over(sim, Box::new(gate), Policy::TrustMinority);
    run(&mut rig.sim, 1500);
    on.set(false);
    let mut after = 0.0f64;
    for _ in 0..3500 {
        rig.sim.tick().expect("tick");
        for i in 0..N {
            after = after.max(dev_mhz(&rig.sim, i).abs());
        }
    }
    let log = rig.log.borrow();
    assert!(matches!(
        log.first().map(|e| e.kind),
        Some(FusionKind::FailSafe)
    ));
    assert!(matches!(
        log.last().map(|e| e.kind),
        Some(FusionKind::Released)
    ));
    drop(log);
    assert!(after <= 25.0, "kick {after}");
    assert!(late_worst(&mut rig.sim) <= 1.0);
}

#[test]
fn failsafe_on_a_loaded_grid_holds_the_pre_attack_secondary() {
    let sim = Sim::new(config(0.002)).expect("sim");
    let on = Rc::new(Cell::new(false));
    let gate = Gate {
        attacked: stack(&sim, &[(1, 60), (2, 60), (3, 60)]),
        bank: sim.bank_handle(),
        on: Rc::clone(&on),
    };
    let mut rig = fused_over(sim, Box::new(gate), Policy::TrustMinority);
    for t in 0..4000 {
        if t == 100 {
            rig.sim.set_dispatch(0, -0.1).expect("dispatch");
        }
        if t == 2000 {
            on.set(true);
        }
        rig.sim.tick().expect("tick");
    }
    let event = first_failsafe(&rig.log).expect("failsafe");
    assert!(
        (38..=46).contains(&event.held_mhz),
        "held {}",
        event.held_mhz
    );
    let dbg_log: Vec<(usize, i16, bool)> = rig
        .log
        .borrow()
        .iter()
        .map(|e| (e.cycle, e.held_mhz, matches!(e.kind, FusionKind::FailSafe)))
        .collect();
    let dbg_sec: Vec<Option<i16>> = (0..N).map(|i| rig.sim.secondary_mhz(i)).collect();
    assert!(
        every_secondary_is(&rig.sim, event.held_mhz),
        "log {dbg_log:?} secondaries {dbg_sec:?}"
    );
    assert!(late_worst(&mut rig.sim) <= 2.0);
}

#[test]
fn a_large_legitimate_load_step_may_trip_the_failsafe_but_always_recovers() {
    let mut rig = fused(&[], 0.002, Policy::TrustMinority);
    run_with_step(&mut rig.sim, 3000, 100, -0.3);
    let last = rig.log.borrow().last().map(|e| e.kind);
    assert!(matches!(last, None | Some(FusionKind::Released)));
    assert!(late_worst(&mut rig.sim) <= 5.0);
}

#[test]
fn bad_configuration_is_rejected() {
    let sim = Sim::new(config(0.0)).expect("sim");
    let no_rollback = Fusion::new(
        Box::new(sim.bank_handle()),
        units(),
        fusion_cfg(Policy::TrustMinority, 0),
    );
    assert_eq!(no_rollback.err(), Some(Error::BadConfig));
    let no_units = Fusion::new(
        Box::new(sim.bank_handle()),
        Vec::new(),
        fusion_cfg(Policy::TrustMinority, 100),
    );
    assert_eq!(no_units.err(), Some(Error::BadConfig));
    let mut cfg = fusion_cfg(Policy::TrustMinority, 100);
    cfg.model.b = complete(5, 10.0);
    let bad_model = Fusion::new(Box::new(sim.bank_handle()), units(), cfg);
    assert_eq!(bad_model.err(), Some(Error::BadConfig));
}
