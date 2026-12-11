use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

#[derive(Debug, Clone)]
pub struct Cusum {
    pub drift_mhz: f64,
    pub threshold_mhz: f64,
    pub clear_after: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Alarm,
    Corrected,
    Cleared,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub cycle: usize,
    pub unit: u8,
    pub kind: Kind,
    pub reading_mhz: i16,
    pub reference_mhz: i16,
}

#[derive(Default)]
struct UnitState {
    s: f64,
    latched: bool,
    quiet: usize,
    cycle: usize,
}

pub struct Defender {
    inner: Box<dyn Link>,
    units: Vec<u8>,
    cfg: Cusum,
    state: BTreeMap<u8, UnitState>,
    log: Rc<RefCell<Vec<Event>>>,
    probe_tid: u16,
}

fn to_raw(x: i16) -> u16 {
    u16::from_be_bytes(x.to_be_bytes())
}

fn from_raw(x: u16) -> i16 {
    i16::from_be_bytes(x.to_be_bytes())
}

fn median_of(values: &mut [i16]) -> Option<i16> {
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        let a = i32::from(*values.get(mid.checked_sub(1)?)?);
        let b = i32::from(*values.get(mid)?);
        i16::try_from((a + b) / 2).ok()
    } else {
        values.get(mid).copied()
    }
}

fn record(
    log: &Rc<RefCell<Vec<Event>>>,
    cycle: usize,
    unit: u8,
    kind: Kind,
    reading_mhz: i16,
    reference_mhz: i16,
) {
    if let Ok(mut entries) = log.try_borrow_mut() {
        entries.push(Event {
            cycle,
            unit,
            kind,
            reading_mhz,
            reference_mhz,
        });
    }
}

fn probe(inner: &mut dyn Link, next_tid: &mut u16, unit: u8) -> Option<i16> {
    let tid = *next_tid;
    *next_tid = next_tid.wrapping_add(1);
    let request = Adu {
        tid,
        unit,
        pdu: Pdu::Request(Request::ReadHoldingRegisters { addr: 0, qty: 2 }),
    };
    let bytes = encode(&request).ok()?;
    let reply = inner.exchange(&bytes)?;
    let adu = decode(&reply, Direction::Response).ok()?;
    if adu.tid != tid || adu.unit != unit {
        return None;
    }
    match adu.pdu {
        Pdu::Response(Response::ReadHoldingRegisters { values }) => {
            values.first().map(|&v| from_raw(v))
        }
        _ => None,
    }
}

impl Defender {
    pub fn median(inner: Box<dyn Link>, units: Vec<u8>, cfg: Cusum) -> Defender {
        Defender {
            inner,
            units,
            cfg,
            state: BTreeMap::new(),
            log: Rc::new(RefCell::new(Vec::new())),
            probe_tid: 1,
        }
    }

    pub fn log(&self) -> Rc<RefCell<Vec<Event>>> {
        Rc::clone(&self.log)
    }
}

impl Link for Defender {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let watched = match decode(frame, Direction::Request) {
            Ok(Adu {
                pdu: Pdu::Request(Request::ReadHoldingRegisters { addr, qty }),
                ..
            }) => addr == 0 && qty >= 1,
            _ => false,
        };
        let reply = self.inner.exchange(frame)?;
        if !watched {
            return Some(reply);
        }
        let Ok(mut adu) = decode(&reply, Direction::Response) else {
            return Some(reply);
        };
        let unit = adu.unit;
        if !self.units.contains(&unit) {
            return Some(reply);
        }
        let r = match &adu.pdu {
            Pdu::Response(Response::ReadHoldingRegisters { values }) => match values.first() {
                Some(&v) => from_raw(v),
                None => return Some(reply),
            },
            _ => return Some(reply),
        };
        let mut others = Vec::new();
        for &u in &self.units {
            if u == unit {
                continue;
            }
            if let Some(v) = probe(self.inner.as_mut(), &mut self.probe_tid, u) {
                others.push(v);
            }
        }
        if others.len() < 2 {
            return Some(reply);
        }
        let Some(reference) = median_of(&mut others) else {
            return Some(reply);
        };
        let res = f64::from((i32::from(r) - i32::from(reference)).abs());
        let state = self.state.entry(unit).or_default();
        let cycle = state.cycle;
        if state.latched {
            if res <= self.cfg.drift_mhz {
                state.quiet = state.quiet.saturating_add(1);
                if state.quiet >= self.cfg.clear_after {
                    state.latched = false;
                    state.s = 0.0;
                    state.quiet = 0;
                    record(&self.log, cycle, unit, Kind::Cleared, r, reference);
                }
            } else {
                state.quiet = 0;
            }
        } else {
            state.s = (state.s + res - self.cfg.drift_mhz).max(0.0);
            if state.s > self.cfg.threshold_mhz {
                state.latched = true;
                state.s = 0.0;
                record(&self.log, cycle, unit, Kind::Alarm, r, reference);
            }
        }
        let latched = state.latched;
        state.cycle = state.cycle.saturating_add(1);
        if latched {
            if let Pdu::Response(Response::ReadHoldingRegisters { values }) = &mut adu.pdu
                && let Some(slot) = values.first_mut()
            {
                *slot = to_raw(reference);
            }
            if let Ok(bytes) = encode(&adu) {
                record(&self.log, cycle, unit, Kind::Corrected, r, reference);
                return Some(bytes);
            }
        }
        Some(reply)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    BadConfig,
}
mod observer;
pub use observer::{Gains, Model, Observer, PowerEvent, PowerKind, Residual};
mod mad;
pub use mad::Mad;
mod trusted;
pub use trusted::Trusted;
mod fusion;
pub use fusion::{Fusion, FusionConfig, FusionEvent, FusionKind, Policy};
