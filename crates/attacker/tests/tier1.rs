use attacker::BiasSpoof;
use plant::{Grid, NOMINAL_HZ, freq_hz};
use sim::{Config, Sim};

fn complete(n: usize, b: f64) -> Vec<Vec<f64>> {
    (0..n)
        .map(|i| (0..n).map(|j| if i == j { 0.0 } else { b }).collect())
        .collect()
}

fn config(n: usize) -> Config {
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

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

#[test]
fn reports_forged_value_for_target_only() {
    let mut sim = Sim::new(config(6)).expect("sim");
    sim.set_wire(Box::new(BiasSpoof::new(
        Box::new(sim.bank_handle()),
        1,
        200,
    )));
    run(&mut sim, 1);
    let report = sim.last_report().expect("report");
    assert_eq!(report.readings[0], Some(200));
    for r in &report.readings[1..] {
        assert_eq!(*r, Some(0));
    }
}

#[test]
fn true_frequency_settles_at_minus_forge_over_n() {
    for n in [4u8, 6, 8] {
        let mut sim = Sim::new(config(usize::from(n))).expect("sim");
        sim.set_wire(Box::new(BiasSpoof::new(
            Box::new(sim.bank_handle()),
            1,
            200,
        )));
        run(&mut sim, 4000);
        let want = -200.0 / f64::from(n);
        for i in 0..usize::from(n) {
            let d = dev_mhz(&sim, i);
            assert!((d - want).abs() < 2.0, "n={n} node {i} at {d}, want {want}");
        }
        let sec = f64::from(sim.secondary_mhz(0).expect("sec"));
        assert!(
            (sec - want).abs() < 2.5,
            "n={n} secondary {sec}, want {want}"
        );
    }
}

#[test]
fn absent_target_changes_nothing() {
    let mut plain_cfg = config(6);
    plain_cfg.dispatch[0] = -0.1;
    let mut atk_cfg = config(6);
    atk_cfg.dispatch[0] = -0.1;
    let mut plain = Sim::new(plain_cfg).expect("sim");
    let mut atk = Sim::new(atk_cfg).expect("sim");
    let spoof = BiasSpoof::new(Box::new(atk.bank_handle()), 99, 200);
    let count = spoof.counter();
    atk.set_wire(Box::new(spoof));
    run(&mut plain, 500);
    run(&mut atk, 500);
    assert_eq!(plain.state(), atk.state());
    assert_eq!(count.get(), 0);
}

#[test]
fn one_rewrite_per_poll() {
    let mut sim = Sim::new(config(6)).expect("sim");
    let spoof = BiasSpoof::new(Box::new(sim.bank_handle()), 1, 200);
    let count = spoof.counter();
    sim.set_wire(Box::new(spoof));
    run(&mut sim, 1);
    let k = count.get();
    assert!(k > 0);
    run(&mut sim, 10);
    assert_eq!(count.get(), 2 * k);
    run(&mut sim, 89);
    assert_eq!(count.get(), 10 * k);
}
