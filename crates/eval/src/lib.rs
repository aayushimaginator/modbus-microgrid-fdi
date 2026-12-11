use attacker::{BiasSpoof, Clock, Collusion, Ramp, Replay, Stealth};
use defender::{
    Cusum, Defender, Event, Fusion, FusionConfig, FusionEvent, FusionKind, Gains, Kind, Model,
    Observer, Policy, PowerEvent, PowerKind, Residual,
};
use nodes::Link;
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const M: f64 = 0.0191;
const D: f64 = 0.0637;
const B: f64 = 10.0;
const DT: f64 = 0.01;
const POLL: usize = 10;
const KI: f64 = 0.8;
const LIMIT: f64 = 1.5;
const ROLLBACK: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Topology {
    Complete,
    Chorded,
    Ring,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Undefended,
    Observer,
    Median,
    Fusion,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Attack {
    None,
    Blind {
        unit: u8,
        bias_mhz: i16,
    },
    Replay {
        unit: u8,
        record_from: usize,
        record_cycles: usize,
    },
    Ramp {
        unit: u8,
        start: usize,
        step_every: usize,
        step_mhz: i16,
        cap_mhz: i16,
    },
    Stealth {
        unit: u8,
        start: usize,
        drift_mhz: i16,
        margin_mhz: i16,
    },
    Collusion {
        units: Vec<u8>,
        bias_mhz: i16,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detectors {
    pub drift_mhz: f64,
    pub threshold_mhz: f64,
    pub clear_after: usize,
    pub drift_mpu: f64,
    pub threshold_mpu: f64,
    pub clear_after_mpu: usize,
}

impl Default for Detectors {
    fn default() -> Detectors {
        Detectors {
            drift_mhz: 8.0,
            threshold_mhz: 60.0,
            clear_after: 10,
            drift_mpu: 100.0,
            threshold_mpu: 400.0,
            clear_after_mpu: 40,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub n: u8,
    pub topology: Topology,
    pub sigma_mhz: f64,
    pub mode: Mode,
    pub attack: Attack,
    pub load_step: Option<(usize, f64)>,
    pub ticks: usize,
    pub seed: u64,
    pub detectors: Detectors,
    pub model_scale: (f64, f64, f64),
}

impl Scenario {
    pub fn new(n: u8, mode: Mode, attack: Attack) -> Scenario {
        Scenario {
            n,
            topology: Topology::Complete,
            sigma_mhz: 0.0,
            mode,
            attack,
            load_step: None,
            ticks: 3000,
            seed: 1,
            detectors: Detectors::default(),
            model_scale: (1.0, 1.0, 1.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub peak_mhz: f64,
    pub late_mhz: f64,
    pub undetected_peak_mhz: f64,
    pub first_alarm: Option<usize>,
    pub flagged_units: Vec<u8>,
    pub failsafe: bool,
    pub corrections: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    BadScenario,
    Sim,
    Defender,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Error::BadScenario => "bad scenario",
            Error::Sim => "simulation failed",
            Error::Defender => "defender rejected its configuration",
        };
        f.write_str(text)
    }
}

impl std::error::Error for Error {}

struct Logs {
    fusion: Option<Rc<RefCell<Vec<FusionEvent>>>>,
    median: Option<Rc<RefCell<Vec<Event>>>>,
    power: Option<Rc<RefCell<Vec<PowerEvent>>>>,
}

struct Rig {
    sim: Sim,
    clock: Clock,
    logs: Logs,
}

fn to_f64(v: usize) -> f64 {
    f64::from(u32::try_from(v).unwrap_or(u32::MAX))
}

fn positive(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

fn unit_ok(unit: u8, n: u8) -> bool {
    (1..=n).contains(&unit)
}

fn distance(i: usize, j: usize, n: usize) -> usize {
    let d = i.abs_diff(j);
    d.min(n.saturating_sub(d))
}

fn susceptance(n: usize, topology: Topology) -> Vec<Vec<f64>> {
    (0..n)
        .map(|i| {
            (0..n)
                .map(|j| {
                    if i == j {
                        return 0.0;
                    }
                    let d = distance(i, j, n);
                    let edge = match topology {
                        Topology::Complete => true,
                        Topology::Chorded => d <= 2,
                        Topology::Ring => d == 1,
                    };
                    if edge { B } else { 0.0 }
                })
                .collect()
        })
        .collect()
}

fn gains() -> Gains {
    Gains {
        kw: 1.0,
        kd: 0.067,
        kq: 0.03,
    }
}

fn cusum(s: &Scenario) -> Cusum {
    Cusum {
        drift_mhz: s.detectors.drift_mhz,
        threshold_mhz: s.detectors.threshold_mhz,
        clear_after: s.detectors.clear_after,
    }
}

fn residual(s: &Scenario) -> Residual {
    Residual {
        drift_mpu: s.detectors.drift_mpu,
        threshold_mpu: s.detectors.threshold_mpu,
        clear_after: s.detectors.clear_after_mpu,
    }
}

fn model(s: &Scenario) -> Model {
    let n = usize::from(s.n);
    let b = susceptance(n, s.topology)
        .into_iter()
        .map(|row| row.into_iter().map(|v| v * s.model_scale.0).collect())
        .collect();
    Model {
        b,
        m: vec![M * s.model_scale.1; n],
        d: vec![D * s.model_scale.2; n],
        dt: DT,
        poll_every: POLL,
    }
}

fn attack_link(sim: &Sim, attack: &Attack, clock: &Clock) -> Box<dyn Link> {
    let base: Box<dyn Link> = Box::new(sim.bank_handle());
    match attack {
        Attack::None => base,
        Attack::Blind { unit, bias_mhz } => Box::new(BiasSpoof::new(base, *unit, *bias_mhz)),
        Attack::Replay {
            unit,
            record_from,
            record_cycles,
        } => Box::new(Replay::new(
            base,
            *unit,
            Rc::clone(clock),
            *record_from,
            *record_cycles,
        )),
        Attack::Ramp {
            unit,
            start,
            step_every,
            step_mhz,
            cap_mhz,
        } => Box::new(Ramp::new(
            base,
            *unit,
            Rc::clone(clock),
            *start,
            *step_every,
            *step_mhz,
            *cap_mhz,
        )),
        Attack::Stealth {
            unit,
            start,
            drift_mhz,
            margin_mhz,
        } => Box::new(Stealth::new(
            base,
            *unit,
            Rc::clone(clock),
            *start,
            *drift_mhz,
            *margin_mhz,
        )),
        Attack::Collusion { units, bias_mhz } => {
            Box::new(Collusion::new(base, units.clone(), *bias_mhz))
        }
    }
}

fn validate(s: &Scenario) -> Result<(), Error> {
    if !(3..=32).contains(&s.n)
        || s.ticks < 100
        || !s.sigma_mhz.is_finite()
        || s.sigma_mhz < 0.0
        || !positive(s.model_scale.0)
        || !positive(s.model_scale.1)
        || !positive(s.model_scale.2)
        || !positive(s.detectors.drift_mhz)
        || !positive(s.detectors.threshold_mhz)
        || !positive(s.detectors.drift_mpu)
        || !positive(s.detectors.threshold_mpu)
        || s.detectors.clear_after == 0
        || s.detectors.clear_after_mpu == 0
    {
        return Err(Error::BadScenario);
    }
    match &s.attack {
        Attack::None => {}
        Attack::Blind { unit, .. }
        | Attack::Replay { unit, .. }
        | Attack::Ramp { unit, .. }
        | Attack::Stealth { unit, .. } => {
            if !unit_ok(*unit, s.n) {
                return Err(Error::BadScenario);
            }
        }
        Attack::Collusion { units, .. } => {
            if units.is_empty() || units.iter().any(|&u| !unit_ok(u, s.n)) {
                return Err(Error::BadScenario);
            }
            let mut sorted = units.clone();
            sorted.sort_unstable();
            if sorted.windows(2).any(|w| matches!(w, [a, b] if a == b)) {
                return Err(Error::BadScenario);
            }
        }
    }
    if let Some((at, p)) = s.load_step
        && (at >= s.ticks || !p.is_finite())
    {
        return Err(Error::BadScenario);
    }
    Ok(())
}

fn build(s: &Scenario) -> Result<Rig, Error> {
    let n = usize::from(s.n);
    let grid =
        Grid::new(susceptance(n, s.topology), vec![M; n], vec![D; n]).map_err(|_| Error::Sim)?;
    let cfg = Config {
        grid,
        dispatch: vec![0.0; n],
        dt: DT,
        poll_every: POLL,
        ki: KI,
        limit_hz: LIMIT,
        sigma_hz: s.sigma_mhz / 1000.0,
        sigma_p: 0.0,
        seed: s.seed,
    };
    let mut sim = Sim::new(cfg).map_err(|_| Error::Sim)?;
    let units: Vec<u8> = (1..=s.n).collect();
    let clock: Clock = Rc::new(Cell::new(0));
    let link = attack_link(&sim, &s.attack, &clock);
    let mut logs = Logs {
        fusion: None,
        median: None,
        power: None,
    };
    match s.mode {
        Mode::Undefended => sim.set_wire(link),
        Mode::Observer => {
            let obs = Observer::new(link, units, model(s), gains(), residual(s))
                .map_err(|_| Error::Defender)?;
            logs.power = Some(obs.log());
            sim.set_wire(Box::new(obs));
        }
        Mode::Median => {
            let d = Defender::median(link, units, cusum(s));
            logs.median = Some(d.log());
            sim.set_wire(Box::new(d));
        }
        Mode::Fusion => {
            let cfg = FusionConfig {
                cusum: cusum(s),
                model: model(s),
                gains: gains(),
                residual: residual(s),
                rollback_cycles: ROLLBACK,
                policy: Policy::TrustMinority,
            };
            let f = Fusion::new(link, units, cfg).map_err(|_| Error::Defender)?;
            logs.fusion = Some(f.log());
            logs.median = Some(f.median_log());
            logs.power = Some(f.power_log());
            sim.set_wire(Box::new(f));
        }
    }
    Ok(Rig { sim, clock, logs })
}

fn first_median(logs: &Logs) -> Option<usize> {
    let rc = logs.median.as_ref()?;
    let entries = rc.try_borrow().ok()?;
    entries
        .iter()
        .find(|e| e.kind == Kind::Alarm)
        .map(|e| e.cycle)
}

fn first_power(logs: &Logs) -> Option<usize> {
    let rc = logs.power.as_ref()?;
    let entries = rc.try_borrow().ok()?;
    entries
        .iter()
        .find(|e| e.kind == PowerKind::Alarm)
        .map(|e| e.cycle)
}

fn median_units(logs: &Logs) -> Vec<u8> {
    let mut v = Vec::new();
    if let Some(rc) = &logs.median
        && let Ok(entries) = rc.try_borrow()
    {
        for e in entries.iter() {
            if e.kind == Kind::Alarm {
                v.push(e.unit);
            }
        }
    }
    v
}

fn power_units(logs: &Logs) -> Vec<u8> {
    let mut v = Vec::new();
    if let Some(rc) = &logs.power
        && let Ok(entries) = rc.try_borrow()
    {
        for e in entries.iter() {
            if e.kind == PowerKind::Alarm {
                v.push(e.unit);
            }
        }
    }
    v
}

fn has_failsafe(logs: &Logs) -> bool {
    if let Some(rc) = &logs.fusion
        && let Ok(entries) = rc.try_borrow()
    {
        return entries.iter().any(|e| e.kind == FusionKind::FailSafe);
    }
    false
}

fn count_corrections(logs: &Logs) -> usize {
    if let Some(rc) = &logs.median
        && let Ok(entries) = rc.try_borrow()
    {
        return entries.iter().filter(|e| e.kind == Kind::Corrected).count();
    }
    0
}

fn execute(s: &Scenario) -> Result<(Outcome, Logs), Error> {
    validate(s)?;
    let mut hit = build(s)?;
    let twin_spec = Scenario {
        mode: Mode::Undefended,
        attack: Attack::None,
        ..s.clone()
    };
    let mut twin = build(&twin_spec)?;
    let mut errs = Vec::with_capacity(s.ticks);
    for t in 0..s.ticks {
        if let Some((at, p)) = s.load_step
            && t == at
        {
            hit.sim.set_dispatch(0, p).map_err(|_| Error::Sim)?;
            twin.sim.set_dispatch(0, p).map_err(|_| Error::Sim)?;
        }
        let cycle = t / POLL;
        hit.clock.set(cycle);
        twin.clock.set(cycle);
        hit.sim.tick().map_err(|_| Error::Sim)?;
        twin.sim.tick().map_err(|_| Error::Sim)?;
        let mut e = 0.0f64;
        for (a, b) in hit.sim.state().omega.iter().zip(&twin.sim.state().omega) {
            let da = 1000.0 * (freq_hz(*a) - NOMINAL_HZ);
            let db = 1000.0 * (freq_hz(*b) - NOMINAL_HZ);
            e = e.max((da - db).abs());
        }
        errs.push(e);
    }
    let peak_mhz = errs.iter().copied().fold(0.0, f64::max);
    let window = (s.ticks / 10).max(1);
    let start = errs.len().saturating_sub(window);
    let mut late_mhz = 0.0f64;
    if let Some(tail) = errs.get(start..)
        && !tail.is_empty()
    {
        let sum: f64 = tail.iter().sum();
        late_mhz = sum / to_f64(tail.len());
    }
    let first_alarm = match s.mode {
        Mode::Undefended => None,
        _ => [first_median(&hit.logs), first_power(&hit.logs)]
            .into_iter()
            .flatten()
            .min(),
    };
    let cutoff = match first_alarm {
        Some(c) => c.saturating_mul(POLL).min(s.ticks),
        None => s.ticks,
    };
    let mut undetected_peak_mhz = 0.0f64;
    for (t, &e) in errs.iter().enumerate() {
        if t < cutoff {
            undetected_peak_mhz = undetected_peak_mhz.max(e);
        }
    }
    let mut flagged_units = match s.mode {
        Mode::Undefended => Vec::new(),
        Mode::Observer => power_units(&hit.logs),
        Mode::Median => median_units(&hit.logs),
        Mode::Fusion => {
            let m = median_units(&hit.logs);
            if m.is_empty() {
                power_units(&hit.logs)
            } else {
                m
            }
        }
    };
    flagged_units.sort_unstable();
    flagged_units.dedup();
    let out = Outcome {
        peak_mhz,
        late_mhz,
        undetected_peak_mhz,
        first_alarm,
        flagged_units,
        failsafe: has_failsafe(&hit.logs),
        corrections: count_corrections(&hit.logs),
    };
    Ok((out, hit.logs))
}

pub fn run(s: &Scenario) -> Result<Outcome, Error> {
    execute(s).map(|(out, _)| out)
}

pub fn sweep(base: &Scenario, attacks: &[Attack]) -> Result<Vec<Outcome>, Error> {
    let mut out = Vec::with_capacity(attacks.len());
    for attack in attacks {
        let s = Scenario {
            attack: attack.clone(),
            ..base.clone()
        };
        out.push(run(&s)?);
    }
    Ok(out)
}

pub fn worst_undetected(base: &Scenario, attacks: &[Attack]) -> Result<f64, Error> {
    Ok(sweep(base, attacks)?
        .iter()
        .map(|o| o.undetected_peak_mhz)
        .fold(0.0, f64::max))
}

fn tune(base: &Scenario, mode: Mode, d0: f64, ratio: f64) -> Result<f64, Error> {
    let mut drift = d0;
    for step in 0..40 {
        let d = Detectors::default();
        let det = if mode == Mode::Median {
            Detectors {
                drift_mhz: drift,
                threshold_mhz: ratio * drift,
                ..d
            }
        } else {
            Detectors {
                drift_mpu: drift,
                threshold_mpu: ratio * drift,
                ..d
            }
        };
        let mut alarmed = false;
        for seed in 1..=4u64 {
            let s = Scenario {
                mode,
                seed,
                detectors: det,
                ..base.clone()
            };
            if run(&s)?.first_alarm.is_some() {
                alarmed = true;
                break;
            }
        }
        if !alarmed {
            return Ok(if step == 0 { d0 } else { drift * 1.25 });
        }
        if step + 1 < 40 {
            drift *= 1.25;
        }
    }
    Ok(drift)
}

pub fn calibrate(n: u8, topology: Topology, sigma_mhz: f64) -> Result<Detectors, Error> {
    let base = Scenario {
        topology,
        sigma_mhz,
        load_step: Some((50, -0.1)),
        ..Scenario::new(n, Mode::Median, Attack::None)
    };
    let drift_mhz = tune(&base, Mode::Median, 8.0, 7.5)?;
    let drift_mpu = tune(&base, Mode::Observer, 100.0, 4.0)?;
    Ok(Detectors {
        drift_mhz,
        threshold_mhz: 7.5 * drift_mhz,
        clear_after: 10,
        drift_mpu,
        threshold_mpu: 4.0 * drift_mpu,
        clear_after_mpu: 40,
    })
}

pub fn attribution_accuracy(
    mode: Mode,
    n: u8,
    topology: Topology,
    sigma_mhz: f64,
    compromised: usize,
    trials: usize,
) -> Result<f64, Error> {
    if trials == 0 || compromised == 0 || compromised >= usize::from(n) {
        return Err(Error::BadScenario);
    }
    if mode == Mode::Undefended {
        return Ok(0.0);
    }
    let det = calibrate(n, topology, sigma_mhz)?;
    let nn = usize::from(n);
    let mut correct = 0usize;
    for t in 0..trials {
        let mut units = Vec::with_capacity(compromised);
        for j in 0..compromised {
            let idx = t.saturating_add(j) % nn;
            let unit = u8::try_from(idx.saturating_add(1)).map_err(|_| Error::BadScenario)?;
            units.push(unit);
        }
        let attack = if compromised == 1 {
            Attack::Blind {
                unit: units.first().copied().unwrap_or(1),
                bias_mhz: 60,
            }
        } else {
            Attack::Collusion {
                units: units.clone(),
                bias_mhz: 60,
            }
        };
        let seed = 100u64.saturating_add(u64::try_from(t).unwrap_or(u64::MAX));
        let s = Scenario {
            topology,
            sigma_mhz,
            ticks: 2000,
            load_step: Some((50, -0.1)),
            seed,
            detectors: det,
            ..Scenario::new(n, mode, attack)
        };
        let out = run(&s)?;
        let mut want = units;
        want.sort_unstable();
        if out.flagged_units == want {
            correct = correct.saturating_add(1);
        }
    }
    Ok(to_f64(correct) / to_f64(trials))
}

pub fn audit_csv(s: &Scenario) -> Result<String, Error> {
    let (_, logs) = execute(s)?;
    let mut out = String::from("layer,cycle,unit,kind,a,b\n");
    if let Some(rc) = &logs.fusion
        && let Ok(entries) = rc.try_borrow()
    {
        for e in entries.iter() {
            let kind = match e.kind {
                FusionKind::FailSafe => "failsafe",
                FusionKind::Released => "released",
            };
            out.push_str(&format!("fusion,{},0,{},{},0\n", e.cycle, kind, e.held_mhz));
        }
    }
    if let Some(rc) = &logs.median
        && let Ok(entries) = rc.try_borrow()
    {
        for e in entries.iter() {
            let kind = match e.kind {
                Kind::Alarm => "alarm",
                Kind::Corrected => "corrected",
                Kind::Cleared => "cleared",
            };
            out.push_str(&format!(
                "median,{},{},{},{},{}\n",
                e.cycle, e.unit, kind, e.reading_mhz, e.reference_mhz
            ));
        }
    }
    if let Some(rc) = &logs.power
        && let Ok(entries) = rc.try_borrow()
    {
        for e in entries.iter() {
            let kind = match e.kind {
                PowerKind::Alarm => "alarm",
                PowerKind::Cleared => "cleared",
            };
            out.push_str(&format!(
                "power,{},{},{},{:.1},0\n",
                e.cycle, e.unit, kind, e.statistic_mpu
            ));
        }
    }
    Ok(out)
}
