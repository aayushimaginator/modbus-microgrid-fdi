mod rng;
pub use rng::Rng;
use std::f64::consts::PI;

pub const NOMINAL_HZ: f64 = 50.0;

pub fn freq_hz(omega: f64) -> f64 {
    NOMINAL_HZ + omega / (2.0 * PI)
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Shape,
    Asymmetric,
    NonPositive,
    BadStep,
}

#[derive(Debug, Clone)]
pub struct Grid {
    b: Vec<Vec<f64>>,
    m: Vec<f64>,
    d: Vec<f64>,
}

impl Grid {
    pub fn new(b: Vec<Vec<f64>>, m: Vec<f64>, d: Vec<f64>) -> Result<Grid, Error> {
        let n = m.len();
        if n == 0 || d.len() != n || b.len() != n || b.iter().any(|row| row.len() != n) {
            return Err(Error::Shape);
        }
        for (i, row) in b.iter().enumerate() {
            for (j, &v) in row.iter().enumerate() {
                if i != j && (v - b[j][i]).abs() > 1e-12 {
                    return Err(Error::Asymmetric);
                }
            }
        }
        for (i, row) in b.iter().enumerate() {
            for (j, &v) in row.iter().enumerate() {
                if i != j && (!v.is_finite() || v < 0.0) {
                    return Err(Error::NonPositive);
                }
            }
        }
        for (&mi, &di) in m.iter().zip(&d) {
            if !mi.is_finite() || mi <= 0.0 || !di.is_finite() || di <= 0.0 {
                return Err(Error::NonPositive);
            }
        }
        Ok(Grid { b, m, d })
    }

    pub fn n(&self) -> usize {
        self.m.len()
    }

    pub fn damping(&self) -> &[f64] {
        &self.d
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub delta: Vec<f64>,
    pub omega: Vec<f64>,
}

impl State {
    pub fn rest(n: usize) -> State {
        State {
            delta: vec![0.0; n],
            omega: vec![0.0; n],
        }
    }
}

pub fn power(grid: &Grid, delta: &[f64]) -> Result<Vec<f64>, Error> {
    if delta.len() != grid.n() {
        return Err(Error::Shape);
    }
    Ok(grid
        .b
        .iter()
        .zip(delta)
        .enumerate()
        .map(|(i, (row, &di))| {
            row.iter()
                .zip(delta)
                .enumerate()
                .map(
                    |(j, (&bij, &dj))| {
                        if i == j { 0.0 } else { bij * (di - dj).sin() }
                    },
                )
                .sum()
        })
        .collect())
}

fn deriv(
    grid: &Grid,
    delta: &[f64],
    omega: &[f64],
    p_inj: &[f64],
) -> Result<(Vec<f64>, Vec<f64>), Error> {
    let p = power(grid, delta)?;
    let acc = p_inj
        .iter()
        .zip(&p)
        .zip(omega)
        .zip(&grid.d)
        .zip(&grid.m)
        .map(|((((&inj, &pwr), &w), &damp), &mass)| (inj - pwr - damp * w) / mass)
        .collect();
    Ok((omega.to_vec(), acc))
}

fn add_scaled(
    delta: &[f64],
    omega: &[f64],
    k: &(Vec<f64>, Vec<f64>),
    h: f64,
) -> (Vec<f64>, Vec<f64>) {
    (
        delta.iter().zip(&k.0).map(|(&x, &dx)| x + h * dx).collect(),
        omega.iter().zip(&k.1).map(|(&x, &dx)| x + h * dx).collect(),
    )
}

fn combine(base: &[f64], a: &[f64], b: &[f64], c: &[f64], d: &[f64], h: f64) -> Vec<f64> {
    base.iter()
        .zip(a)
        .zip(b)
        .zip(c)
        .zip(d)
        .map(|((((&x, &ka), &kb), &kc), &kd)| x + h * (ka + 2.0 * kb + 2.0 * kc + kd))
        .collect()
}

pub fn step(grid: &Grid, s: &State, p_inj: &[f64], dt: f64) -> Result<State, Error> {
    let n = grid.n();
    if s.delta.len() != n || s.omega.len() != n || p_inj.len() != n {
        return Err(Error::Shape);
    }
    if !dt.is_finite() || dt <= 0.0 {
        return Err(Error::BadStep);
    }
    let half = dt / 2.0;
    let k1 = deriv(grid, &s.delta, &s.omega, p_inj)?;
    let (d2, w2) = add_scaled(&s.delta, &s.omega, &k1, half);
    let k2 = deriv(grid, &d2, &w2, p_inj)?;
    let (d3, w3) = add_scaled(&s.delta, &s.omega, &k2, half);
    let k3 = deriv(grid, &d3, &w3, p_inj)?;
    let (d4, w4) = add_scaled(&s.delta, &s.omega, &k3, dt);
    let k4 = deriv(grid, &d4, &w4, p_inj)?;
    let sixth = dt / 6.0;
    Ok(State {
        delta: combine(&s.delta, &k1.0, &k2.0, &k3.0, &k4.0, sixth),
        omega: combine(&s.omega, &k1.1, &k2.1, &k3.1, &k4.1, sixth),
    })
}
