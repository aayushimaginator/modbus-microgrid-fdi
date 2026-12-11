use crate::{Cusum, Error, Event, Kind, UnitState, from_raw, probe, record, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

pub struct Trusted {
    inner: Box<dyn Link>,
    units: Vec<u8>,
    trusted: u8,
    cfg: Cusum,
    state: BTreeMap<u8, UnitState>,
    log: Rc<RefCell<Vec<Event>>>,
    probe_tid: u16,
}

impl Trusted {
    pub fn new(
        inner: Box<dyn Link>,
        units: Vec<u8>,
        trusted: u8,
        cfg: Cusum,
    ) -> Result<Trusted, Error> {
        let mut sorted = units.clone();
        sorted.sort_unstable();
        if units.len() < 2
            || !units.contains(&trusted)
            || sorted.windows(2).any(|w| matches!(w, [a, b] if a == b))
            || !cfg.drift_mhz.is_finite()
            || cfg.drift_mhz < 0.0
            || !cfg.threshold_mhz.is_finite()
            || cfg.threshold_mhz <= 0.0
            || cfg.clear_after == 0
        {
            return Err(Error::BadConfig);
        }
        Ok(Trusted {
            inner,
            units,
            trusted,
            cfg,
            state: BTreeMap::new(),
            log: Rc::new(RefCell::new(Vec::new())),
            probe_tid: 1,
        })
    }

    pub fn log(&self) -> Rc<RefCell<Vec<Event>>> {
        Rc::clone(&self.log)
    }
}

impl Link for Trusted {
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
        if unit == self.trusted || !self.units.contains(&unit) {
            return Some(reply);
        }
        let r = match &adu.pdu {
            Pdu::Response(Response::ReadHoldingRegisters { values }) => match values.first() {
                Some(&v) => from_raw(v),
                None => return Some(reply),
            },
            _ => return Some(reply),
        };
        let Some(reference) = probe(self.inner.as_mut(), &mut self.probe_tid, self.trusted) else {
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
