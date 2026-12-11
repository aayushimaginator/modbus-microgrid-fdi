use attacker::{Clock, Stealth};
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

fn expected_bias(c: usize, start: usize, drift: i16, margin: i16) -> i16 {
    if c < start {
        0
    } else {
        (drift - margin).max(0)
    }
}

#[test]
fn stealth_sits_margin_below_the_drift_from_start_on() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Stealth::new(truth_link(&truth), 3, Rc::clone(&clock), 5, 8, 2);
    for c in 0..12usize {
        clock.set(c);
        let got = read(&mut link, 3, 0, 1)[0];
        assert_eq!(got, 100 + expected_bias(c, 5, 8, 2), "cycle {c}");
    }
}

#[test]
fn a_margin_beyond_the_drift_never_goes_negative() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Stealth::new(truth_link(&truth), 3, Rc::clone(&clock), 0, 8, 20);
    let counter = link.counter();
    for c in 0..10usize {
        clock.set(c);
        assert_eq!(read(&mut link, 3, 0, 1)[0], 100);
    }
    assert_eq!(counter.get(), 0);
}

#[test]
fn other_units_other_registers_and_writes_are_untouched() {
    let truth = Rc::new(Cell::new(100i16));
    let clock: Clock = Rc::new(Cell::new(0));
    let mut link = Stealth::new(truth_link(&truth), 3, Rc::clone(&clock), 0, 8, 2);
    clock.set(4);
    assert_eq!(read(&mut link, 4, 0, 1), vec![100]);
    assert_eq!(read(&mut link, 3, 1, 2), vec![1234, 77]);
    assert_eq!(read(&mut link, 3, 0, 3), vec![106, 1234, 77]);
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
    let mut link = Stealth::new(truth_link(&truth), 3, Rc::clone(&clock), 5, 8, 2);
    let counter = link.counter();
    for c in 0..12usize {
        clock.set(c);
        read(&mut link, 3, 0, 1);
    }
    assert_eq!(counter.get(), 7);
}

#[test]
fn the_plant_is_untouched_before_start() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut plain = Sim::new(config(6, 0.0)).expect("sim");
    let mut hit = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Stealth::new(Box::new(hit.bank_handle()), 3, Rc::clone(&clock), 50, 8, 2);
    hit.set_wire(Box::new(wire));
    let idle = Rc::new(Cell::new(0));
    drive(&mut plain, &idle, 0, 495);
    drive(&mut hit, &clock, 0, 495);
    for i in 0..6 {
        assert_eq!(dev_mhz(&plain, i), dev_mhz(&hit, i));
        assert_eq!(plain.secondary_mhz(i), hit.secondary_mhz(i));
    }
}

#[test]
fn an_undefended_stealth_bias_costs_bias_over_n() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut sim = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Stealth::new(Box::new(sim.bank_handle()), 3, Rc::clone(&clock), 50, 8, 2);
    sim.set_wire(Box::new(wire));
    drive(&mut sim, &clock, 0, 3000);
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!((-1.3..=-0.7).contains(&d), "node {i} dev {d}");
    }
}
