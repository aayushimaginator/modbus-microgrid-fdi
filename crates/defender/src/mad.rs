use crate::{Error, Event, Kind, from_raw, probe, record, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::RefCell;
use std::rc::Rc;

pub struct Mad {
    inner: Box<dyn Link>,
    units: Vec<u8>,
    k: f64,
    floor_mhz: f64,
    log: Rc<RefCell<Vec<Event>>>,
    probe_tid: u16,
    cycle: usize,
    seen: Vec<u8>,
    flagged: Vec<u8>,
    reference: i16,
    ready: bool,
}

fn twice_median(values: &mut [i32]) -> Option<i32> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        values
            .get(mid.checked_sub(1)?)?
            .checked_add(*values.get(mid)?)
    } else {
        values.get(mid)?.checked_mul(2)
    }
}

impl Mad {
    pub fn new(inner: Box<dyn Link>, units: Vec<u8>, k: f64, floor_mhz: f64) -> Result<Mad, Error> {
        if units.is_empty()
            || !k.is_finite()
            || k <= 0.0
            || !floor_mhz.is_finite()
            || floor_mhz <= 0.0
        {
            return Err(Error::BadConfig);
        }
        Ok(Mad {
            inner,
            units,
            k,
            floor_mhz,
            log: Rc::new(RefCell::new(Vec::new())),
            probe_tid: 1,
            cycle: 0,
            seen: Vec::new(),
            flagged: Vec::new(),
            reference: 0,
            ready: false,
        })
    }

    pub fn log(&self) -> Rc<RefCell<Vec<Event>>> {
        Rc::clone(&self.log)
    }

    fn refresh(&mut self, unit: u8, raw: i16) -> bool {
        let mut xs = Vec::with_capacity(self.units.len());
        for &u in &self.units {
            if u == unit {
                xs.push(i32::from(raw));
            } else if let Some(v) = probe(self.inner.as_mut(), &mut self.probe_tid, u) {
                xs.push(i32::from(v));
            } else {
                return false;
            }
        }
        let mut sorted = xs.clone();
        let Some(t) = twice_median(&mut sorted) else {
            return false;
        };
        let devs: Vec<i32> = xs
            .iter()
            .map(|&x| x.saturating_mul(2).saturating_sub(t).saturating_abs())
            .collect();
        let mut sorted_devs = devs.clone();
        let Some(td) = twice_median(&mut sorted_devs) else {
            return false;
        };
        let scale = (1.4826 * (f64::from(td) / 4.0)).max(self.floor_mhz);
        let limit = self.k * scale;
        let rounded = if t >= 0 {
            t.saturating_add(1) / 2
        } else {
            t.saturating_sub(1) / 2
        };
        let Ok(reference) = i16::try_from(rounded) else {
            return false;
        };
        self.flagged.clear();
        for (&u, &d) in self.units.iter().zip(&devs) {
            if f64::from(d) / 2.0 > limit {
                self.flagged.push(u);
            }
        }
        self.reference = reference;
        self.ready = true;
        true
    }
}

impl Link for Mad {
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
        let raw = match &adu.pdu {
            Pdu::Response(Response::ReadHoldingRegisters { values }) => match values.first() {
                Some(&v) => from_raw(v),
                None => return Some(reply),
            },
            _ => return Some(reply),
        };
        if self.seen.contains(&unit) {
            self.seen.clear();
            self.ready = false;
            self.cycle = self.cycle.saturating_add(1);
        }
        if !self.ready && !self.refresh(unit, raw) {
            return Some(reply);
        }
        self.seen.push(unit);
        if !self.flagged.contains(&unit) {
            return Some(reply);
        }
        let reference = self.reference;
        if let Pdu::Response(Response::ReadHoldingRegisters { values }) = &mut adu.pdu
            && let Some(slot) = values.first_mut()
        {
            *slot = to_raw(reference);
        }
        if let Ok(bytes) = encode(&adu) {
            record(&self.log, self.cycle, unit, Kind::Corrected, raw, reference);
            return Some(bytes);
        }
        Some(reply)
    }
}
