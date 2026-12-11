use crate::Error;
use nodes::Link;
use std::cell::RefCell;
use std::f64::consts::TAU;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub b: Vec<Vec<f64>>,
    pub m: Vec<f64>,
    pub d: Vec<f64>,
    pub dt: f64,
    pub poll_every: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gains {
    pub kw: f64,
    pub kd: f64,
    pub kq: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Residual {
    pub drift_mpu: f64,
    pub threshold_mpu: f64,
    pub clear_after: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PowerKind {
    Alarm,
    Cleared,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PowerEvent {
    pub cycle: usize,
    pub kind: PowerKind,
    pub unit: u8,
    pub statistic_mpu: f64,
}

pub struct Observer {
    inner: Box<dyn Link>,
    units: Vec<u8>,
    l: Vec<Vec<f64>>,
    m: Vec<f64>,
    damp: Vec<f64>,
    dt: f64,
    poll_every: usize,
    gains: Gains,
    cfg: Residual,
    omega: Vec<f64>,
    delta: Vec<f64>,
    input: Vec<f64>,
    wsec: Vec<f64>,
    s: Vec<f64>,
    latched: bool,
    quiet: usize,
    alarm_idx: usize,
    cycle: usize,
    primed: bool,
    probe_tid: u16,
    log: Rc<RefCell<Vec<PowerEvent>>>,
}

fn be16(bytes: &[u8], offset: usize) -> Option<u16> {
    let hi = *bytes.get(offset)?;
    let lo = *bytes.get(offset.checked_add(1)?)?;
    Some(u16::from_be_bytes([hi, lo]))
}

fn reg_i16(bytes: &[u8], offset: usize) -> Option<i16> {
    Some(i16::from_be_bytes(be16(bytes, offset)?.to_be_bytes()))
}

fn probe_frame(tid: u16, unit: u8) -> Vec<u8> {
    let mut frame = Vec::with_capacity(12);
    frame.extend_from_slice(&tid.to_be_bytes());
    frame.extend_from_slice(&[0, 0]);
    frame.extend_from_slice(&6u16.to_be_bytes());
    frame.push(unit);
    frame.push(3);
    frame.extend_from_slice(&0u16.to_be_bytes());
    frame.extend_from_slice(&2u16.to_be_bytes());
    frame
}

fn probe_reply(resp: &[u8], tid: u16, unit: u8) -> Option<(i16, i16)> {
    if be16(resp, 0)? != tid || *resp.get(6)? != unit || *resp.get(7)? != 3 {
        return None;
    }
    if *resp.get(8)? < 4 {
        return None;
    }
    Some((reg_i16(resp, 9)?, reg_i16(resp, 11)?))
}

fn write_target(req: &[u8], units: &[u8]) -> Option<(usize, i16)> {
    let unit = *req.get(6)?;
    let idx = units.iter().position(|&u| u == unit)?;
    let addr = be16(req, 8)?;
    match *req.get(7)? {
        6 => {
            if addr != 2 {
                return None;
            }
            Some((idx, reg_i16(req, 10)?))
        }
        16 => {
            let end = addr.checked_add(be16(req, 10)?)?;
            if addr > 2 || end <= 2 {
                return None;
            }
            let off = usize::from(2u16.checked_sub(addr)?);
            let at = off.checked_mul(2)?.checked_add(13)?;
            Some((idx, reg_i16(req, at)?))
        }
        _ => None,
    }
}

impl Observer {
    pub fn new(
        inner: Box<dyn Link>,
        units: Vec<u8>,
        model: Model,
        gains: Gains,
        cfg: Residual,
    ) -> Result<Observer, Error> {
        let n = units.len();
        if n == 0
            || model.b.len() != n
            || model
                .b
                .iter()
                .any(|row| row.len() != n || row.iter().any(|v| !v.is_finite()))
            || model.m.len() != n
            || model.d.len() != n
            || model.m.iter().any(|&v| !v.is_finite() || v <= 0.0)
            || model.d.iter().any(|&v| !v.is_finite() || v < 0.0)
            || !model.dt.is_finite()
            || model.dt <= 0.0
            || model.poll_every == 0
            || !gains.kw.is_finite()
            || !gains.kd.is_finite()
            || !gains.kq.is_finite()
            || !cfg.drift_mpu.is_finite()
            || cfg.drift_mpu < 0.0
            || !cfg.threshold_mpu.is_finite()
            || cfg.threshold_mpu <= 0.0
            || cfg.clear_after == 0
        {
            return Err(Error::BadConfig);
        }
        let mut l = Vec::with_capacity(n);
        for (i, row) in model.b.iter().enumerate() {
            let sum: f64 = row.iter().sum();
            let mut out = Vec::with_capacity(n);
            for (j, &bij) in row.iter().enumerate() {
                out.push(if i == j { sum - bij } else { -bij });
            }
            l.push(out);
        }
        Ok(Observer {
            inner,
            units,
            l,
            m: model.m,
            damp: model.d,
            dt: model.dt,
            poll_every: model.poll_every,
            gains,
            cfg,
            omega: vec![0.0; n],
            delta: vec![0.0; n],
            input: vec![0.0; n],
            wsec: vec![0.0; n],
            s: vec![0.0; n],
            latched: false,
            quiet: 0,
            alarm_idx: 0,
            cycle: 0,
            primed: false,
            probe_tid: 1,
            log: Rc::new(RefCell::new(Vec::new())),
        })
    }

    pub fn log(&self) -> Rc<RefCell<Vec<PowerEvent>>> {
        Rc::clone(&self.log)
    }

    fn record(&self, kind: PowerKind, unit: u8, statistic_mpu: f64) {
        if let Ok(mut entries) = self.log.try_borrow_mut() {
            entries.push(PowerEvent {
                cycle: self.cycle,
                kind,
                unit,
                statistic_mpu,
            });
        }
    }

    fn l_delta(&self) -> Vec<f64> {
        let mut out = Vec::with_capacity(self.delta.len());
        for row in &self.l {
            let mut acc = 0.0;
            for (lij, &dj) in row.iter().zip(&self.delta) {
                acc += *lij * dj;
            }
            out.push(acc);
        }
        out
    }

    fn note_write(&mut self, idx: usize, value: i16, resp: &[u8]) {
        if !resp.get(7).is_some_and(|&fc| fc & 0x80 == 0) {
            return;
        }
        if let Some(slot) = self.wsec.get_mut(idx) {
            *slot = f64::from(value) * TAU / 1000.0;
        }
    }

    fn step(&mut self) {
        let n = self.units.len();
        let mut omega_read = Vec::with_capacity(n);
        let mut p_read = Vec::with_capacity(n);
        for &unit in &self.units {
            let tid = self.probe_tid;
            self.probe_tid = self.probe_tid.wrapping_add(1);
            let request = probe_frame(tid, unit);
            let Some(resp) = self.inner.exchange(&request) else {
                return;
            };
            let Some((r0, r1)) = probe_reply(&resp, tid, unit) else {
                return;
            };
            omega_read.push(f64::from(r0) * TAU / 1000.0);
            p_read.push(f64::from(r1) / 1000.0);
        }
        if self.primed {
            for _ in 0..self.poll_every {
                let ld = self.l_delta();
                for (i, w) in self.omega.iter_mut().enumerate() {
                    let drive = self.input[i] + self.damp[i] * self.wsec[i];
                    let acc = (drive - ld[i] - self.damp[i] * *w) / self.m[i];
                    *w += self.dt * acc;
                }
                for (dl, &w) in self.delta.iter_mut().zip(&self.omega) {
                    *dl += self.dt * w;
                }
            }
        }
        let ld = self.l_delta();
        let mut r = Vec::with_capacity(n);
        for (i, (w, ui)) in self.omega.iter_mut().zip(self.input.iter_mut()).enumerate() {
            let nu_w = omega_read[i] - *w;
            let nu_p = p_read[i] - ld[i];
            *w += self.gains.kw * nu_w;
            *ui += self.gains.kd * nu_w + self.gains.kq * nu_p;
            r.push(nu_p.abs() * 1000.0);
        }
        self.primed = true;
        self.cycle = self.cycle.saturating_add(1);
        for (s, &ri) in self.s.iter_mut().zip(&r) {
            *s = (*s + ri - self.cfg.drift_mpu).max(0.0);
        }
        if self.latched {
            if r.iter().all(|&ri| ri <= self.cfg.drift_mpu) {
                self.quiet = self.quiet.saturating_add(1);
            } else {
                self.quiet = 0;
            }
            if self.quiet >= self.cfg.clear_after {
                if let Some(&unit) = self.units.get(self.alarm_idx) {
                    self.record(PowerKind::Cleared, unit, 0.0);
                }
                self.latched = false;
                self.s.fill(0.0);
                self.quiet = 0;
            }
        } else {
            let mut pick = None;
            let mut best = self.cfg.threshold_mpu;
            for (idx, (&unit, &s)) in self.units.iter().zip(&self.s).enumerate() {
                if s > best {
                    best = s;
                    pick = Some((idx, unit));
                }
            }
            if let Some((idx, unit)) = pick {
                self.alarm_idx = idx;
                self.latched = true;
                self.quiet = 0;
                self.record(PowerKind::Alarm, unit, best);
            }
        }
    }
}

impl Link for Observer {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let write = write_target(frame, &self.units);
        if write.is_some_and(|(idx, _)| idx == 0) {
            self.step();
        }
        let resp = self.inner.exchange(frame);
        if let (Some((idx, value)), Some(bytes)) = (write, &resp) {
            self.note_write(idx, value, bytes);
        }
        resp
    }
}
