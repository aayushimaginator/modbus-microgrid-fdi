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

fn base() -> Config {
    let n = 6;
    Config {
        grid: Grid::new(complete(n, 10.0), vec![0.0191; n], vec![0.0637; n]).expect("grid"),
        dispatch: vec![0.0; n],
        dt: 0.01,
        poll_every: 10,
        ki: 0.8,
        limit_hz: 1.5,
        sigma_hz: 0.0,
        sigma_p: 0.0,
        seed: 1,
    }
}

fn dev_mhz(sim: &Sim, i: usize) -> f64 {
    1000.0 * (freq_hz(sim.state().omega[i]) - NOMINAL_HZ)
}

struct Tap {
    inner: Rc<RefCell<Bank>>,
    calls: Rc<Cell<usize>>,
}

impl Link for Tap {
    fn exchange(&mut self, req: &[u8]) -> Option<Vec<u8>> {
        self.calls.set(self.calls.get() + 1);
        self.inner.exchange(req)
    }
}

struct Cut;

impl Link for Cut {
    fn exchange(&mut self, _req: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

fn loaded(cfg: Config) -> Sim {
    let mut sim = Sim::new(cfg).expect("sim");
    sim.set_dispatch(0, -0.1).expect("dispatch");
    sim
}

#[test]
fn handle_shares_state_with_sim() {
    let mut sim = loaded(base());
    run(&mut sim, 100);
    let h = sim.bank_handle();
    let mut any_nonzero = false;
    for i in 0..6u8 {
        let via_handle = h.borrow().node(i + 1).expect("node").secondary_mhz();
        let via_sim = sim.secondary_mhz(usize::from(i)).expect("sec");
        assert_eq!(via_handle, via_sim);
        any_nonzero |= via_sim != 0;
    }
    assert!(any_nonzero);
}

#[test]
fn tap_sees_one_burst_per_poll() {
    let mut sim = loaded(base());
    let calls = Rc::new(Cell::new(0));
    sim.set_wire(Box::new(Tap {
        inner: sim.bank_handle(),
        calls: Rc::clone(&calls),
    }));
    assert_eq!(calls.get(), 0);
    run(&mut sim, 1);
    let k = calls.get();
    assert!(k > 0);
    run(&mut sim, 10);
    assert_eq!(calls.get(), 2 * k);
    run(&mut sim, 89);
    assert_eq!(calls.get(), 10 * k);
}

#[test]
fn tap_is_transparent() {
    let mut plain = loaded(base());
    let mut tapped = loaded(base());
    tapped.set_wire(Box::new(Tap {
        inner: tapped.bank_handle(),
        calls: Rc::new(Cell::new(0)),
    }));
    run(&mut plain, 300);
    run(&mut tapped, 300);
    assert_eq!(plain.state(), tapped.state());
}

#[test]
fn cut_wire_leaves_primary_droop_only() {
    let mut sim = loaded(base());
    sim.set_wire(Box::new(Cut));
    run(&mut sim, 1500);
    for i in 0..6 {
        assert_eq!(sim.secondary_mhz(i), Some(0));
        let d = dev_mhz(&sim, i);
        assert!((-45.0..-38.0).contains(&d), "node {i} at {d} mHz");
    }
}
