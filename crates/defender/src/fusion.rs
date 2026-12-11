use crate::{
    Cusum, Defender, Error, Event, Gains, Kind, Model, Observer, PowerEvent, PowerKind, Residual,
    from_raw, to_raw,
};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Policy {
    TrustMinority,
    Conservative,
}

pub struct FusionConfig {
    pub cusum: Cusum,
    pub model: Model,
    pub gains: Gains,
    pub residual: Residual,
    pub rollback_cycles: usize,
    pub policy: Policy,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FusionKind {
    FailSafe,
    Released,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FusionEvent {
    pub cycle: usize,
    pub kind: FusionKind,
    pub held_mhz: i16,
}

pub struct Fusion {
    top: Box<dyn Link>,
    units: Vec<u8>,
    policy: Policy,
    rollback_cycles: usize,
    cycle: usize,
    active: bool,
    hold: Vec<i16>,
    ring: Vec<VecDeque<(usize, i16)>>,
    median_log: Rc<RefCell<Vec<Event>>>,
    power_log: Rc<RefCell<Vec<PowerEvent>>>,
    median_cursor: usize,
    power_cursor: usize,
    observer_latched: bool,
    d1_latched: Vec<bool>,
    log: Rc<RefCell<Vec<FusionEvent>>>,
}

fn write_info(req: &Adu, units: &[u8]) -> Option<(usize, i16, Option<usize>)> {
    let idx = units.iter().position(|&u| u == req.unit)?;
    match &req.pdu {
        Pdu::Request(Request::WriteSingleRegister { addr, value }) if *addr == 2 => {
            Some((idx, from_raw(*value), None))
        }
        Pdu::Request(Request::WriteMultipleRegisters { addr, values }) => {
            let qty = u16::try_from(values.len()).ok()?;
            let end = addr.checked_add(qty)?;
            if *addr > 2 || end <= 2 {
                return None;
            }
            let off = usize::from(2u16.checked_sub(*addr)?);
            Some((idx, from_raw(*values.get(off)?), Some(off)))
        }
        _ => None,
    }
}

fn read_target(req: &Adu, units: &[u8]) -> bool {
    if !units.contains(&req.unit) {
        return false;
    }
    match &req.pdu {
        Pdu::Request(Request::ReadHoldingRegisters { addr, qty }) => *addr == 0 && *qty >= 1,
        _ => false,
    }
}

fn held_pdu(req: &Adu, off: Option<usize>, held: i16) -> Option<Pdu> {
    let k = match off {
        None => {
            return Some(Pdu::Request(Request::WriteSingleRegister {
                addr: 2,
                value: to_raw(held),
            }));
        }
        Some(k) => k,
    };
    match &req.pdu {
        Pdu::Request(Request::WriteMultipleRegisters { addr, values }) => {
            let mut vs = values.clone();
            let slot = vs.get_mut(k)?;
            *slot = to_raw(held);
            Some(Pdu::Request(Request::WriteMultipleRegisters {
                addr: *addr,
                values: vs,
            }))
        }
        _ => None,
    }
}

fn held_for(ring: &VecDeque<(usize, i16)>, target: usize) -> i16 {
    let mut value = 0;
    if let Some(&(_, oldest)) = ring.front() {
        value = oldest;
    }
    for &(cycle, v) in ring {
        if cycle <= target {
            value = v;
        }
    }
    value
}

impl Fusion {
    pub fn new(inner: Box<dyn Link>, units: Vec<u8>, cfg: FusionConfig) -> Result<Fusion, Error> {
        if units.is_empty() || cfg.rollback_cycles == 0 {
            return Err(Error::BadConfig);
        }
        let n = units.len();
        let observer = Observer::new(inner, units.clone(), cfg.model, cfg.gains, cfg.residual)
            .map_err(|_| Error::BadConfig)?;
        let power_log = observer.log();
        let d1 = Defender::median(Box::new(observer), units.clone(), cfg.cusum);
        let median_log = d1.log();
        let capacity = cfg.rollback_cycles.saturating_add(1);
        Ok(Fusion {
            top: Box::new(d1),
            units,
            policy: cfg.policy,
            rollback_cycles: cfg.rollback_cycles,
            cycle: 0,
            active: false,
            hold: vec![0; n],
            ring: (0..n).map(|_| VecDeque::with_capacity(capacity)).collect(),
            median_log,
            power_log,
            median_cursor: 0,
            power_cursor: 0,
            observer_latched: false,
            d1_latched: vec![false; n],
            log: Rc::new(RefCell::new(Vec::new())),
        })
    }

    pub fn log(&self) -> Rc<RefCell<Vec<FusionEvent>>> {
        Rc::clone(&self.log)
    }

    pub fn median_log(&self) -> Rc<RefCell<Vec<Event>>> {
        Rc::clone(&self.median_log)
    }

    pub fn power_log(&self) -> Rc<RefCell<Vec<PowerEvent>>> {
        Rc::clone(&self.power_log)
    }

    fn record(&self, kind: FusionKind, held_mhz: i16) {
        if let Ok(mut entries) = self.log.try_borrow_mut() {
            entries.push(FusionEvent {
                cycle: self.cycle,
                kind,
                held_mhz,
            });
        }
    }

    fn decide(&mut self) {
        if let Ok(entries) = self.power_log.try_borrow() {
            while let Some(e) = entries.get(self.power_cursor) {
                self.observer_latched = e.kind == PowerKind::Alarm;
                self.power_cursor = self.power_cursor.saturating_add(1);
            }
        }
        if let Ok(entries) = self.median_log.try_borrow() {
            while let Some(e) = entries.get(self.median_cursor) {
                if e.kind != Kind::Corrected
                    && let Some(idx) = self.units.iter().position(|&u| u == e.unit)
                    && let Some(flag) = self.d1_latched.get_mut(idx)
                {
                    *flag = e.kind == Kind::Alarm;
                }
                self.median_cursor = self.median_cursor.saturating_add(1);
            }
        }
        let flagged = self.d1_latched.iter().filter(|&&f| f).count();
        let majority = flagged == 0 || flagged.saturating_mul(2) >= self.units.len();
        let conservative = self.policy == Policy::Conservative;
        let unattributed = self.observer_latched && (conservative || majority);
        if unattributed && !self.active {
            self.active = true;
            let target = self.cycle.saturating_sub(self.rollback_cycles);
            for (h, r) in self.hold.iter_mut().zip(&self.ring) {
                *h = held_for(r, target);
            }
            self.record(
                FusionKind::FailSafe,
                self.hold.first().copied().unwrap_or(0),
            );
        } else if !unattributed && self.active {
            self.active = false;
            self.record(
                FusionKind::Released,
                self.hold.first().copied().unwrap_or(0),
            );
        }
    }
}

impl Link for Fusion {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let Ok(req) = decode(frame, Direction::Request) else {
            return self.top.exchange(frame);
        };
        if let Some((idx, intended, off)) = write_info(&req, &self.units) {
            if idx == 0 {
                self.cycle = self.cycle.saturating_add(1);
            }
            if let Some(ring) = self.ring.get_mut(idx) {
                ring.push_back((self.cycle, intended));
                if ring.len() > self.rollback_cycles.saturating_add(1) {
                    ring.pop_front();
                }
            }
            if idx == 0 {
                self.decide();
            }
            if !self.active {
                return self.top.exchange(frame);
            }
            let Some(&held) = self.hold.get(idx) else {
                return self.top.exchange(frame);
            };
            let Some(pdu) = held_pdu(&req, off, held) else {
                return self.top.exchange(frame);
            };
            let modified = Adu {
                tid: req.tid,
                unit: req.unit,
                pdu,
            };
            let Ok(bytes) = encode(&modified) else {
                return self.top.exchange(frame);
            };
            let reply = self.top.exchange(&bytes)?;
            if off.is_some() {
                return Some(reply);
            }
            let Ok(mut adu) = decode(&reply, Direction::Response) else {
                return Some(reply);
            };
            if let Pdu::Response(Response::WriteSingleRegister { value, .. }) = &mut adu.pdu {
                *value = to_raw(intended);
            }
            return match encode(&adu) {
                Ok(bytes) => Some(bytes),
                Err(_) => Some(reply),
            };
        }
        let watched = read_target(&req, &self.units);
        let reply = self.top.exchange(frame)?;
        if !watched || !self.active {
            return Some(reply);
        }
        let Ok(mut adu) = decode(&reply, Direction::Response) else {
            return Some(reply);
        };
        if let Pdu::Response(Response::ReadHoldingRegisters { values }) = &mut adu.pdu
            && let Some(slot) = values.first_mut()
        {
            *slot = 0;
        }
        match encode(&adu) {
            Ok(bytes) => Some(bytes),
            Err(_) => Some(reply),
        }
    }
}
