use crate::{Clock, from_raw, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::Link;
use std::cell::Cell;
use std::rc::Rc;

pub struct Replay {
    inner: Box<dyn Link>,
    unit: u8,
    clock: Clock,
    record_from: usize,
    record_cycles: usize,
    store: Vec<Option<i16>>,
    count: Rc<Cell<usize>>,
}

impl Replay {
    pub fn new(
        inner: Box<dyn Link>,
        unit: u8,
        clock: Clock,
        record_from: usize,
        record_cycles: usize,
    ) -> Replay {
        Replay {
            inner,
            unit,
            clock,
            record_from,
            record_cycles,
            store: vec![None; record_cycles],
            count: Rc::new(Cell::new(0)),
        }
    }

    pub fn counter(&self) -> Rc<Cell<usize>> {
        Rc::clone(&self.count)
    }

    fn replay_value(&mut self, honest: i16) -> Option<i16> {
        if self.record_cycles == 0 {
            return None;
        }
        let c = self.clock.get();
        let end = self.record_from.saturating_add(self.record_cycles);
        if (self.record_from..end).contains(&c) {
            let idx = c.checked_sub(self.record_from)?;
            let slot = self.store.get_mut(idx)?;
            *slot = Some(honest);
            None
        } else if c >= end {
            let idx = c.checked_sub(end)?.checked_rem(self.record_cycles)?;
            self.store.get(idx).copied().flatten()
        } else {
            None
        }
    }
}

impl Link for Replay {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        let qualifies = match decode(frame, Direction::Request) {
            Ok(Adu {
                unit,
                pdu: Pdu::Request(Request::ReadHoldingRegisters { addr, qty }),
                ..
            }) => unit == self.unit && addr == 0 && qty > 0,
            _ => false,
        };
        let reply = self.inner.exchange(frame)?;
        if !qualifies {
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
        let Some(forged) = self.replay_value(honest) else {
            return Some(reply);
        };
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
