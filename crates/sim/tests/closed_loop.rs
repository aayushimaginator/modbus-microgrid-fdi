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

fn make(cfg: Config) -> Sim {
    Sim::new(cfg).expect("sim")
}

fn run(sim: &mut Sim, ticks: usize) {
    for _ in 0..ticks {
        sim.tick().expect("tick");
    }
}

fn dev_mhz(sim: &Sim, i: usize) -> f64 {
    1000.0 * (freq_hz(sim.state().omega[i]) - NOMINAL_HZ)
}

fn stepped(mut cfg: Config) -> Sim {
    cfg.dispatch[0] = -0.1;
    make(cfg)
}

#[test]
fn rest_stays_at_rest() {
    let mut sim = make(config(6));
    run(&mut sim, 500);
    for i in 0..6 {
        assert!(dev_mhz(&sim, i).abs() < 1e-9);
        assert_eq!(sim.secondary_mhz(i), Some(0));
    }
}

#[test]
fn load_step_sags_then_secondary_restores() {
    let mut sim = stepped(config(6));
    let mut worst0 = 0.0_f64;
    let mut worst_rest = 0.0_f64;
    for _ in 0..1500 {
        sim.tick().expect("tick");
        worst0 = worst0.min(dev_mhz(&sim, 0));
        for i in 1..6 {
            worst_rest = worst_rest.min(dev_mhz(&sim, i));
        }
    }
    assert!((-45.0..-28.0).contains(&worst0), "node 0 sag {worst0}");
    assert!(
        (-40.0..-25.0).contains(&worst_rest),
        "other sag {worst_rest}"
    );
    for i in 0..6 {
        assert!(dev_mhz(&sim, i).abs() < 1.0, "node {i} not restored");
        assert!(matches!(sim.secondary_mhz(i), Some(41..=43)));
    }
    assert_eq!(sim.secondary_mhz(0), sim.secondary_mhz(5));
}

#[test]
fn ten_ms_and_one_ms_agree() {
    let mut coarse = stepped(config(6));
    let mut fine_cfg = config(6);
    fine_cfg.dt = 0.001;
    fine_cfg.poll_every = 100;
    let mut fine = stepped(fine_cfg);
    run(&mut coarse, 2000);
    run(&mut fine, 20000);
    for i in 0..6 {
        assert!((dev_mhz(&coarse, i) - dev_mhz(&fine, i)).abs() < 1.0);
    }
    let a = coarse.secondary_mhz(0).expect("sec");
    let b = fine.secondary_mhz(0).expect("sec");
    assert!((i32::from(a) - i32::from(b)).abs() <= 1);
}

#[test]
fn same_seed_same_trajectory_different_seed_differs() {
    let noisy = |seed: u64| {
        let mut cfg = config(6);
        cfg.sigma_hz = 0.002;
        cfg.sigma_p = 0.002;
        cfg.seed = seed;
        stepped(cfg)
    };
    let mut a = noisy(7);
    let mut b = noisy(7);
    let mut c = noisy(8);
    run(&mut a, 500);
    run(&mut b, 500);
    run(&mut c, 500);
    assert_eq!(a.state(), b.state());
    assert_ne!(a.state(), c.state());
}

#[test]
fn small_sensor_noise_barely_matters() {
    let mut cfg = config(6);
    cfg.sigma_hz = 0.002;
    cfg.sigma_p = 0.002;
    let mut sim = stepped(cfg);
    run(&mut sim, 1500);
    let mut late = 0.0_f64;
    for _ in 0..500 {
        sim.tick().expect("tick");
        for i in 0..6 {
            late = late.max(dev_mhz(&sim, i).abs());
        }
    }
    assert!(late < 3.0, "late deviation {late}");
    assert!(matches!(sim.secondary_mhz(0), Some(38..=46)));
}

#[test]
fn bad_configs_are_rejected() {
    let mut short = config(6);
    short.dispatch.pop();
    assert!(Sim::new(short).is_err());
    let mut no_poll = config(6);
    no_poll.poll_every = 0;
    assert!(Sim::new(no_poll).is_err());
    let mut no_dt = config(6);
    no_dt.dt = 0.0;
    assert!(Sim::new(no_dt).is_err());
}

#[test]
fn set_dispatch_and_lookup_reject_unknown_nodes() {
    let mut sim = make(config(6));
    assert!(sim.set_dispatch(0, -0.1).is_ok());
    assert!(sim.set_dispatch(6, -0.1).is_err());
    assert_eq!(sim.secondary_mhz(6), None);
}
