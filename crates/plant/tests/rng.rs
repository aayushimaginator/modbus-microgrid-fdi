use plant::Rng;

fn moments(xs: &[f64]) -> (f64, f64) {
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
    (mean, var.sqrt())
}

fn draw(r: &mut Rng, n: usize) -> Vec<f64> {
    (0..n).map(|_| r.gaussian()).collect()
}

#[test]
fn pcg32_known_answers() {
    let mut r = Rng::with_stream(42, 54);
    let got: Vec<u32> = (0..6).map(|_| r.next_u32()).collect();
    assert_eq!(
        got,
        vec![
            0xa15c02b7, 0x7b47f409, 0xba1d3330, 0x83d2f293, 0xbfa4784b, 0xcbed606e
        ]
    );
}

#[test]
fn same_seed_same_sequence() {
    let mut a = Rng::new(7);
    let mut b = Rng::new(7);
    for _ in 0..100 {
        assert_eq!(a.next_u32(), b.next_u32());
    }
}

#[test]
fn different_seeds_and_streams_differ() {
    let first = |mut r: Rng| (0..8).map(|_| r.next_u32()).collect::<Vec<_>>();
    assert_ne!(first(Rng::new(1)), first(Rng::new(2)));
    assert_ne!(first(Rng::with_stream(1, 1)), first(Rng::with_stream(1, 2)));
}

#[test]
fn uniform_is_in_unit_interval_with_mean_half() {
    let mut r = Rng::new(3);
    let xs: Vec<f64> = (0..20_000).map(|_| r.next_f64()).collect();
    assert!(xs.iter().all(|x| (0.0..1.0).contains(x)));
    assert!((moments(&xs).0 - 0.5).abs() < 0.01);
}

#[test]
fn gaussian_has_unit_moments() {
    let xs = draw(&mut Rng::new(1), 100_000);
    let (mean, sd) = moments(&xs);
    assert!(mean.abs() < 0.02);
    assert!((sd - 1.0).abs() < 0.02);
}

#[test]
fn gaussian_one_sigma_fraction() {
    let xs = draw(&mut Rng::new(5), 100_000);
    let inside = xs.iter().filter(|x| x.abs() < 1.0).count() as f64 / 100_000.0;
    assert!((inside - 0.6827).abs() < 0.01);
}

#[test]
fn gaussian_is_finite_and_reproducible() {
    let a = draw(&mut Rng::new(9), 100_000);
    let b = draw(&mut Rng::new(9), 100_000);
    assert!(a.iter().all(|x| x.is_finite()));
    assert_eq!(a, b);
}

#[test]
fn normal_scales_and_shifts() {
    let mut r = Rng::new(11);
    let xs: Vec<f64> = (0..100_000).map(|_| r.normal(3.0, 0.5)).collect();
    let (mean, sd) = moments(&xs);
    assert!((mean - 3.0).abs() < 0.01);
    assert!((sd - 0.5).abs() < 0.01);
}
