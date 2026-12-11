use crate::{Clock, from_raw, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::Cell;
use std::rc::Rc;

pub struct Ramp {
    inner: Box<dyn Link>,
    unit: u8,
    clock: Clock,
    start: usize,
    step_every: usize,
    step_mhz: i16,
    cap_mhz: i16,
    count: Rc<Cell<usize>>,
}

impl Ramp {
    pub fn new(
        inner: Box<dyn Link>,
        unit: u8,
        clock: Clock,
        start: usize,
        step_every: usize,
        step_mhz: i16,
        cap_mhz: i16,
    ) -> Ramp {
        Ramp {
            inner,
            unit,
            clock,
            start,
            step_every,
            step_mhz,
            cap_mhz,
            count: Rc::new(Cell::new(0)),
        }
    }

    pub fn counter(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.count)
    }

    fn bias(&self) -> i16 {
        let c = self.clock.get();
        if c < self.start {
            return 0;
        }
        let every = self.step_every.max(1);
        let steps = i32::try_from(c.saturating_sub(self.start) / every).unwrap_or(i32::MAX);
        let cap = i32::from(self.cap_mhz).saturating_abs();
        let raw = i32::from(self.step_mhz).saturating_mul(steps);
        let clamped = raw.clamp(-cap, cap);
        i16::try_from(clamped).unwrap_or(if clamped < 0 { i16::MIN } else { i16::MAX })
    }
}

impl Link for Ramp {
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
