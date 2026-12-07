use nodes::{Bank, Link, Master, Node, PollReport, mhz_to_omega, omega_to_mhz, pu_to_milli};
use plant::{Grid, Rng, State};
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct Config {
    pub grid: Grid,
    pub dispatch: Vec<f64>,
    pub dt: f64,
    pub poll_every: usize,
    pub ki: f64,
    pub limit_hz: f64,
    pub sigma_hz: f64,
    pub sigma_p: f64,
    pub seed: u64,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Plant(plant::Error),
    Config,
    NoNode,
    Busy,
}

pub struct Sim {
    grid: Grid,
    dispatch: Vec<f64>,
    dt: f64,
    poll_every: usize,
    sigma_hz: f64,
    sigma_p: f64,
    bank: Rc<RefCell<Bank>>,
    wire: Box<dyn Link>,
    master: Master,
    state: State,
    rng_f: Vec<Rng>,
    rng_p: Vec<Rng>,
    tick_count: usize,
    last_report: Option<PollReport>,
}

fn unit_of(i: usize) -> Result<u8, Error> {
    u8::try_from(i.checked_add(1).ok_or(Error::Config)?).map_err(|_| Error::Config)
}

impl Sim {
    pub fn new(cfg: Config) -> Result<Sim, Error> {
        let n = cfg.grid.n();
        let ok = |x: f64| x.is_finite() && x >= 0.0;
        if cfg.dispatch.len() != n
            || cfg.poll_every == 0
            || !cfg.dt.is_finite()
            || cfg.dt <= 0.0
            || !ok(cfg.ki)
            || !ok(cfg.limit_hz)
            || !ok(cfg.sigma_hz)
            || !ok(cfg.sigma_p)
            || cfg.dispatch.iter().any(|p| !p.is_finite())
            || u8::try_from(n).is_err()
        {
            return Err(Error::Config);
        }
        let period = f64::from(u32::try_from(cfg.poll_every).map_err(|_| Error::Config)?);
        let mut bank = Bank::new();
        let mut units = Vec::with_capacity(n);
        let mut rng_f = Vec::with_capacity(n);
        let mut rng_p = Vec::with_capacity(n);
        for i in 0..n {
            let unit = unit_of(i)?;
            bank.add(Node::new(unit));
            units.push(unit);
            let stream = u64::try_from(i)
                .map_err(|_| Error::Config)?
                .checked_mul(2)
                .ok_or(Error::Config)?;
            rng_f.push(Rng::with_stream(cfg.seed, stream));
            rng_p.push(Rng::with_stream(
                cfg.seed,
                stream.checked_add(1).ok_or(Error::Config)?,
            ));
        }
        let bank = Rc::new(RefCell::new(bank));
        let wire: Box<dyn Link> = Box::new(Rc::clone(&bank));
        Ok(Sim {
            grid: cfg.grid,
            dispatch: cfg.dispatch,
            dt: cfg.dt,
            poll_every: cfg.poll_every,
            sigma_hz: cfg.sigma_hz,
            sigma_p: cfg.sigma_p,
            master: Master::new(units, cfg.ki, cfg.dt * period, cfg.limit_hz),
            bank,
            wire,
            state: State::rest(n),
            rng_f,
            rng_p,
            tick_count: 0,
            last_report: None,
        })
    }

    pub fn tick(&mut self) -> Result<(), Error> {
        let n = self.grid.n();
        let p = plant::power(&self.grid, &self.state.delta).map_err(Error::Plant)?;
        {
            let mut bank = self.bank.try_borrow_mut().map_err(|_| Error::Busy)?;
            for i in 0..n {
                let unit = unit_of(i)?;
                let omega = self.state.omega.get(i).copied().ok_or(Error::Config)?;
                let elec = p.get(i).copied().ok_or(Error::Config)?;
                let df = self
                    .rng_f
                    .get_mut(i)
                    .ok_or(Error::Config)?
                    .normal(0.0, self.sigma_hz);
                let dp = self
                    .rng_p
                    .get_mut(i)
                    .ok_or(Error::Config)?
                    .normal(0.0, self.sigma_p);
                if let Some(node) = bank.node_mut(unit) {
                    node.set_measurements(
                        omega_to_mhz(omega + 2.0 * PI * df),
                        pu_to_milli(elec + dp),
                    );
                }
            }
        }
        if self.tick_count.is_multiple_of(self.poll_every) {
            self.last_report = Some(self.master.poll(self.wire.as_mut()));
        }
        let mut p_inj = self.dispatch.clone();
        {
            let bank = self.bank.try_borrow().map_err(|_| Error::Busy)?;
            for (i, inj) in p_inj.iter_mut().enumerate() {
                if let Some(node) = bank.node(unit_of(i)?) {
                    let damp = self.grid.damping().get(i).copied().ok_or(Error::Config)?;
                    *inj += damp * mhz_to_omega(node.secondary_mhz());
                }
            }
        }
        self.state = plant::step(&self.grid, &self.state, &p_inj, self.dt).map_err(Error::Plant)?;
        self.tick_count = self.tick_count.checked_add(1).ok_or(Error::Config)?;
        Ok(())
    }

    pub fn set_dispatch(&mut self, node: usize, p: f64) -> Result<(), Error> {
        let slot = self.dispatch.get_mut(node).ok_or(Error::NoNode)?;
        if !p.is_finite() {
            return Err(Error::Config);
        }
        *slot = p;
        Ok(())
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn secondary_mhz(&self, node: usize) -> Option<i16> {
        let unit = u8::try_from(node.checked_add(1)?).ok()?;
        Some(self.bank.try_borrow().ok()?.node(unit)?.secondary_mhz())
    }
    pub fn bank_handle(&self) -> Rc<RefCell<Bank>> {
        Rc::clone(&self.bank)
    }

    pub fn set_wire(&mut self, wire: Box<dyn Link>) {
        self.wire = wire;
    }
    pub fn last_report(&self) -> Option<&PollReport> {
        self.last_report.as_ref()
    }
}
