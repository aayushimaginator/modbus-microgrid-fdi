use crate::{from_raw, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::Cell;
use std::rc::Rc;

pub struct Collusion {
    inner: Box<dyn Link>,
    units: Vec<u8>,
    bias_mhz: i16,
    count: Rc<Cell<usize>>,
}

impl Collusion {
    pub fn new(inner: Box<dyn Link>, units: Vec<u8>, bias_mhz: i16) -> Collusion {
        Collusion {
            inner,
            units,
            bias_mhz,
            count: Rc::new(Cell::new(0)),
        }
    }

    pub fn counter(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.count)
    }
}

impl Link for Collusion {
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
        if !self.units.contains(&adu.unit) {
            return Some(reply);
        }
        let Pdu::Response(Response::ReadHoldingRegisters { values }) = &mut adu.pdu else {
            return Some(reply);
        };
        let Some(slot) = values.first_mut() else {
            return Some(reply);
        };
        let honest = from_raw(*slot);
        let forged = honest.saturating_add(self.bias_mhz);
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
