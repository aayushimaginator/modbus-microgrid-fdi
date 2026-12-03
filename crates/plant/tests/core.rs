use plant::{Grid, NOMINAL_HZ, State, freq_hz, power, step};
use std::f64::consts::PI;

const M: f64 = 0.0191;
const D: f64 = 0.0637;

fn two() -> Grid {
    Grid::new(
        vec![vec![0.0, 10.0], vec![10.0, 0.0]],
        vec![M; 2],
        vec![D; 2],
    )
    .unwrap()
}

fn run(g: &Grid, mut s: State, p: &[f64], dt: f64, secs: f64) -> State {
    let n = (secs / dt).round() as usize;
    for _ in 0..n {
        s = step(g, &s, p, dt).unwrap();
    }
    s
}

#[test]
fn rest_stays_at_rest() {
    let s = run(&two(), State::rest(2), &[0.0, 0.0], 1e-3, 10.0);
    assert!(s.omega.iter().all(|w| w.abs() < 1e-12));
    assert!(s.delta.iter().all(|d| d.abs() < 1e-12));
}

#[test]
fn power_matches_hand_calc() {
    let p = power(&two(), &[0.3, -0.1]).unwrap();
    let want = 10.0 * 0.4f64.sin();
    assert!((p[0] - want).abs() < 1e-12);
    assert!((p[1] + want).abs() < 1e-12);
}

#[test]
fn power_sums_to_zero_on_a_mesh() {
    let b = vec![
        vec![0.0, 5.0, 8.0],
        vec![5.0, 0.0, 4.0],
        vec![8.0, 4.0, 0.0],
    ];
    let g = Grid::new(b, vec![M; 3], vec![D; 3]).unwrap();
    let p = power(&g, &[0.2, -0.5, 0.9]).unwrap();
    assert!(p.iter().sum::<f64>().abs() < 1e-12);
}

#[test]
fn balanced_step_settles_with_zero_frequency_error() {
    let s = run(&two(), State::rest(2), &[0.5, -0.5], 1e-3, 20.0);
    assert!(s.omega.iter().all(|w| w.abs() < 1e-6));
    assert!(((s.delta[0] - s.delta[1]) - 0.05f64.asin()).abs() < 1e-6);
}

#[test]
fn imbalance_gives_droop_frequency() {
    let p = [-0.1, -0.1];
    let want = p.iter().sum::<f64>() / (2.0 * D);
    let s = run(&two(), State::rest(2), &p, 1e-3, 30.0);
    assert!(s.omega.iter().all(|w| (w - want).abs() < 1e-6));
    assert!((freq_hz(s.omega[0]) - (NOMINAL_HZ + want / (2.0 * PI))).abs() < 1e-6);
}

#[test]
fn freq_hz_conversion() {
    assert_eq!(freq_hz(0.0), 50.0);
    assert!((freq_hz(2.0 * PI * 0.1) - 50.1).abs() < 1e-12);
}

#[test]
fn rk4_is_accurate_at_coarse_steps() {
    let g = two();
    let a = run(&g, State::rest(2), &[0.5, -0.5], 1e-3, 1.0);
    let b = run(&g, State::rest(2), &[0.5, -0.5], 5e-4, 1.0);
    assert!((a.omega[0] - b.omega[0]).abs() < 1e-5);
    assert!((a.delta[0] - b.delta[0]).abs() < 1e-5);
}

#[test]
fn bad_grids_are_rejected() {
    let ok = vec![vec![0.0, 10.0], vec![10.0, 0.0]];
    let asym = vec![vec![0.0, 10.0], vec![9.0, 0.0]];
    let neg = vec![vec![0.0, -10.0], vec![-10.0, 0.0]];
    assert!(Grid::new(asym, vec![M; 2], vec![D; 2]).is_err());
    assert!(Grid::new(ok.clone(), vec![M; 3], vec![D; 2]).is_err());
    assert!(Grid::new(ok.clone(), vec![0.0; 2], vec![D; 2]).is_err());
    assert!(Grid::new(neg, vec![M; 2], vec![D; 2]).is_err());
}

#[test]
fn step_rejects_bad_inputs() {
    let g = two();
    assert!(step(&g, &State::rest(3), &[0.0, 0.0], 1e-3).is_err());
    assert!(step(&g, &State::rest(2), &[0.0], 1e-3).is_err());
    assert!(step(&g, &State::rest(2), &[0.0, 0.0], 0.0).is_err());
    assert!(step(&g, &State::rest(2), &[0.0, 0.0], -1e-3).is_err());
}
