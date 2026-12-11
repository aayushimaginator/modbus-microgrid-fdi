use attacker::{Clock, Ramp};
use nodes::Link;
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};
use std::cell::Cell;
use std::rc::Rc;

const POLL: usize = 10;

struct Truth {
    reg0: Rc<Cell<i16>>,
}

impl Link for Truth {
    fn exchange(&mut self, req: &[u8]) -> Option<Vec<u8>> {
        let unit = *req.get(6)?;
        let function = *req.get(7)?;
        if function != 3 {
            return Some(req.to_vec());
        }
        let addr = usize::from(u16::from_be_bytes([*req.get(8)?, *req.get(9)?]));
        let qty = usize::from(u16::from_be_bytes([*req.get(10)?, *req.get(11)?]));
        let regs = [self.reg0.get(), 1234, 77];
        let mut out = vec![
            req[0],
            req[1],
            0,
            0,
            0,
            0,
            unit,
            3,
            u8::try_from(2 * qty).ok()?,
        ];
        for k in 0..qty {
            out.extend_from_slice(&regs.get(addr + k).copied().unwrap_or(0).to_be_bytes());
        }
        let len = u16::try_from(out.len() - 6).ok()?;
        out[4..6].copy_from_slice(&len.to_be_bytes());
        Some(out)
    }
}

fn read_frame(unit: u8, addr: u16, qty: u16) -> Vec<u8> {
    let mut f = vec![0, 1, 0, 0, 0, 6, unit, 3];
    f.extend_from_slice(&addr.to_be_bytes());
    f.extend_from_slice(&qty.to_be_bytes());
    f
}

fn write_frame(unit: u8, addr: u16, value: i16) -> Vec<u8> {
    let mut f = vec![0, 2, 0, 0, 0, 6, unit, 6];
    f.extend_from_slice(&addr.to_be_bytes());
    f.extend_from_slice(&value.to_be_bytes());
    f
}

fn read(link: &mut impl Link, unit: u8, addr: u16, qty: u16) -> Vec<i16> {
    let resp = link.exchange(&read_frame(unit, addr, qty)).expect("reply");
    resp[9..]
        .chunks(2)
        .map(|c| i16::from_be_bytes([c[0], c[1]]))
        .collect()
}

fn truth_link(value: &Rc<Cell<i16>>) -> Box<dyn Link> {
    Box::new(Truth {
        reg0: Rc::clone(value),
    })
}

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
        poll_every: POLL,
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

fn drive(sim: &mut Sim, clock: &Clock, from: usize, ticks: usize) {
    for t in from..from + ticks {
        clock.set(t / POLL);
        sim.tick().expect("tick");
    }
}

fn expected_bias(c: usize, start: usize, every: usize, step: i16, cap: i16) -> i16 {
    if c < start {
        return 0;
    }
    let k = i32::try_from((c - start) / every.max(1)).expect("steps");
    let raw = i32::from(step) * k;
    let limit = i32::from(cap).abs();
    i16::try_from(raw.clamp(-limit, limit)).expect("fits")
}

fn staircase(step: i16) {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Ramp::new(truth_link(&truth), 3, Rc::clone(&clock), 2, 3, step, 12);
    for c in 0..20usize {
        clock.set(c);
        let got = read(&mut link, 3, 0, 1)[0];
        assert_eq!(got, 100 + expected_bias(c, 2, 3, step, 12), "cycle {c}");
    }
}

#[test]
fn ramp_climbs_in_steps_then_holds_at_the_cap() {
    staircase(5);
}

#[test]
fn a_negative_step_ramps_down_to_minus_the_cap() {
    staircase(-5);
}

#[test]
fn several_reads_in_one_cycle_see_the_same_bias() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Ramp::new(truth_link(&truth), 3, Rc::clone(&clock), 0, 2, 4, 40);
    clock.set(7);
    let a = read(&mut link, 3, 0, 1)[0];
    let b = read(&mut link, 3, 0, 2)[0];
    let c = read(&mut link, 3, 0, 3)[0];
    assert_eq!((a, b, c), (112, 112, 112));
}

#[test]
fn a_zero_step_interval_is_treated_as_one() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Ramp::new(truth_link(&truth), 3, Rc::clone(&clock), 0, 0, 2, 100);
    clock.set(5);
    assert_eq!(read(&mut link, 3, 0, 1)[0], 110);
}

#[test]
fn other_units_other_registers_and_writes_are_untouched() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Ramp::new(truth_link(&truth), 3, Rc::clone(&clock), 0, 1, 5, 50);
    clock.set(8);
    assert_eq!(read(&mut link, 4, 0, 1), vec![100]);
    assert_eq!(read(&mut link, 3, 1, 2), vec![1234, 77]);
    assert_eq!(read(&mut link, 3, 0, 3), vec![140, 1234, 77]);
    let frame = write_frame(3, 2, 55);
    let mut direct = Truth {
        reg0: Rc::clone(&truth),
    };
    assert_eq!(link.exchange(&frame), direct.exchange(&frame));
}

#[test]
fn counter_counts_only_biased_replies() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Ramp::new(truth_link(&truth), 3, Rc::clone(&clock), 2, 3, 5, 12);
    let counter = link.counter();
    for c in 0..20usize {
        clock.set(c);
        read(&mut link, 3, 0, 1);
    }
    let biased = (0..20usize)
        .filter(|&c| expected_bias(c, 2, 3, 5, 12) != 0)
        .count();
    assert_eq!(counter.get(), biased);
}

#[test]
fn the_plant_is_untouched_before_the_ramp_starts() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut plain = Sim::new(config(6, 0.0)).expect("sim");
    let mut hit = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Ramp::new(
        Box::new(hit.bank_handle()),
        3,
        Rc::clone(&clock),
        100,
        10,
        1,
        30,
    );
    hit.set_wire(Box::new(wire));
    let idle = Rc::new(Cell::new(0));
    drive(&mut plain, &idle, 0, 900);
    drive(&mut hit, &clock, 0, 900);
    for i in 0..6 {
        assert_eq!(dev_mhz(&plain, i), dev_mhz(&hit, i));
        assert_eq!(plain.secondary_mhz(i), hit.secondary_mhz(i));
    }
}

#[test]
fn an_undefended_ramp_settles_at_cap_over_n() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut sim = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Ramp::new(
        Box::new(sim.bank_handle()),
        3,
        Rc::clone(&clock),
        0,
        10,
        1,
        30,
    );
    sim.set_wire(Box::new(wire));
    drive(&mut sim, &clock, 0, 6000);
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!((-6.0..=-4.0).contains(&d), "node {i} dev {d}");
    }
}
