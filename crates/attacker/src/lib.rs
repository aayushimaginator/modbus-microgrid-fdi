use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::Cell;
use std::rc::Rc;

pub struct BiasSpoof {
    inner: Box<dyn Link>,
    unit: u8,
    bias_mhz: i16,
    count: Rc<Cell<usize>>,
}

fn to_raw(x: i16) -> u16 {
    u16::from_be_bytes(x.to_be_bytes())
}

fn from_raw(x: u16) -> i16 {
    i16::from_be_bytes(x.to_be_bytes())
}

impl BiasSpoof {
    pub fn new(inner: Box<dyn Link>, unit: u8, bias_mhz: i16) -> BiasSpoof {
        BiasSpoof {
            inner,
            unit,
            bias_mhz,
            count: Rc::new(Cell::new(0)),
        }
    }

    pub fn counter(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.count)
    }
}

impl Link for BiasSpoof {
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
        *slot = to_raw(from_raw(*slot).saturating_add(self.bias_mhz));
        match encode(&adu) {
            Ok(bytes) => {
                self.count.set(self.count.get().saturating_add(1));
                Some(bytes)
            }
            Err(_) => Some(reply),
        }
    }
}
pub type Clock = std::rc::Rc<std::cell::Cell<usize>>;
mod replay;
pub use replay::Replay;
mod ramp;
pub use ramp::Ramp;
mod stealth;
pub use stealth::Stealth;
mod collusion;
pub use collusion::Collusion;
