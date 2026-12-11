use crate::{Clock, from_raw, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::Cell;
use std::rc::Rc;

pub struct Stealth {
    inner: Box<dyn Link>,
    unit: u8,
    clock: Clock,
    start: usize,
    drift_mhz: i16,
    margin_mhz: i16,
    count: Rc<Cell<usize>>,
}

impl Stealth {
    pub fn new(
        inner: Box<dyn Link>,
        unit: u8,
        clock: Clock,
        start: usize,
        drift_mhz: i16,
        margin_mhz: i16,
    ) -> Stealth {
        Stealth {
            inner,
            unit,
            clock,
            start,
            drift_mhz,
            margin_mhz,
            count: Rc::new(Cell::new(0)),
        }
    }

    pub fn counter(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.count)
    }

    fn bias(&self) -> i16 {
        if self.clock.get() < self.start {
            return 0;
        }
        let bias = (i32::from(self.drift_mhz) - i32::from(self.margin_mhz)).max(0);
        i16::try_from(bias).unwrap_or(i16::MAX)
    }
}

impl Link for Stealth {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let covers_zero = match decode(frame, Direction::Request) {
            Ok(Adu {
                pdu: Pdu::Request(Request::ReadHoldingRegisters { addr, qty }),
                ..
            }) => addr == 0 && qty > 0,
            _ => false,
        };
        let reply = self.inner.exchange(frame)?;
        if !covers_zero {
            return Some(reply);
        }
        let Ok(mut adu) = decode(&reply, Direction::Response) else {
            return Some(reply);
        };
        if adu.unit != self.unit {
            return Some(reply);
        }
        let Pdu::Response(Response::ReadHoldingRegisters { values }) = &mut adu.pdu else {
            return Some(reply);
        };
        let Some(slot) = values.first_mut() else {
            return Some(reply);
        };
        let honest = from_raw(*slot);
        let forged = honest.saturating_add(self.bias());
        if forged == honest {
            return Some(reply);
        }
        *slot = to_raw(forged);
        match encode(&adu) {
            Ok(bytes) => {
                self.count.set(self.count.get().saturating_add(1));
                Some(bytes)
            }
            Err(_) => Some(reply),
        }
    }
}
