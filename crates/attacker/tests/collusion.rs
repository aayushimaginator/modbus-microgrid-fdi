use attacker::{BiasSpoof, Clock, Collusion};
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

#[test]
fn only_the_listed_units_are_biased() {
    let truth = Rc::new(Cell::new(100i16));
    let mut link = Collusion::new(truth_link(&truth), vec![2, 4, 5], 7);
    for unit in 1..=6u8 {
        let want = if matches!(unit, 2 | 4 | 5) { 107 } else { 100 };
        assert_eq!(read(&mut link, unit, 0, 1), vec![want], "unit {unit}");
    }
}

#[test]
fn only_register_zero_is_touched_and_writes_pass() {
    let truth = Rc::new(Cell::new(100i16));
    let mut link = Collusion::new(truth_link(&truth), vec![2, 4, 5], 7);
    assert_eq!(read(&mut link, 2, 0, 3), vec![107, 1234, 77]);
    assert_eq!(read(&mut link, 2, 1, 2), vec![1234, 77]);
    let frame = write_frame(2, 2, 55);
    let mut direct = Truth {
        reg0: Rc::clone(&truth),
    };
    assert_eq!(link.exchange(&frame), direct.exchange(&frame));
}

#[test]
fn a_negative_bias_lowers_the_reading() {
    let truth = Rc::new(Cell::new(100i16));
    let mut link = Collusion::new(truth_link(&truth), vec![1, 2], -30);
    assert_eq!(read(&mut link, 1, 0, 1), vec![70]);
    assert_eq!(read(&mut link, 3, 0, 1), vec![100]);
}

#[test]
fn the_bias_saturates_instead_of_wrapping() {
    let truth = Rc::new(Cell::new(32765i16));
    let mut link = Collusion::new(truth_link(&truth), vec![1], 7);
    assert_eq!(read(&mut link, 1, 0, 1), vec![32767]);
    truth.set(-32765);
    let mut link = Collusion::new(truth_link(&truth), vec![1], -7);
    assert_eq!(read(&mut link, 1, 0, 1), vec![-32768]);
}

#[test]
fn an_empty_conspiracy_is_inert() {
    let truth = Rc::new(Cell::new(100i16));
    let mut link = Collusion::new(truth_link(&truth), Vec::new(), 50);
    let counter = link.counter();
    for unit in 1..=6u8 {
        assert_eq!(read(&mut link, unit, 0, 1), vec![100]);
    }
    assert_eq!(counter.get(), 0);
}

#[test]
fn counter_counts_forged_replies() {
    let truth = Rc::new(Cell::new(100i16));
    let mut link = Collusion::new(truth_link(&truth), vec![2, 4], 7);
    let counter = link.counter();
    for unit in 1..=6u8 {
        read(&mut link, unit, 0, 1);
        read(&mut link, unit, 1, 2);
    }
    assert_eq!(counter.get(), 2);
}

#[test]
fn collusion_equals_a_stack_of_single_spoofs() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut stacked = Sim::new(config(6, 0.0)).expect("sim");
    let mut chain: Box<dyn Link> = Box::new(stacked.bank_handle());
    for unit in 1..=4u8 {
        chain = Box::new(BiasSpoof::new(chain, unit, 60));
    }
    stacked.set_wire(chain);
    let mut colluding = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Collusion::new(Box::new(colluding.bank_handle()), vec![1, 2, 3, 4], 60);
    colluding.set_wire(Box::new(wire));
    drive(&mut stacked, &clock, 0, 3000);
    drive(&mut colluding, &clock, 0, 3000);
    for i in 0..6 {
        assert_eq!(dev_mhz(&stacked, i), dev_mhz(&colluding, i));
        assert_eq!(stacked.secondary_mhz(i), colluding.secondary_mhz(i));
    }
}

#[test]
fn four_of_six_undefended_costs_four_sixths_of_the_bias() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut sim = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Collusion::new(Box::new(sim.bank_handle()), vec![1, 2, 3, 4], 60);
    sim.set_wire(Box::new(wire));
    drive(&mut sim, &clock, 0, 3000);
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!((-41.0..=-39.0).contains(&d), "node {i} dev {d}");
    }
}

#[test]
fn common_mode_bias_on_every_unit_costs_the_full_bias() {
    let clock: Clock = Rc::new(Cell::new(0));
    let mut sim = Sim::new(config(6, 0.0)).expect("sim");
    let wire = Collusion::new(Box::new(sim.bank_handle()), (1..=6).collect(), 60);
    sim.set_wire(Box::new(wire));
    drive(&mut sim, &clock, 0, 3000);
    for i in 0..6 {
        let d = dev_mhz(&sim, i);
        assert!((-61.0..=-59.0).contains(&d), "node {i} dev {d}");
    }
}
