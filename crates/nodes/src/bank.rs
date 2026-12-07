use crate::Node;
use modbus::{Adu, Direction, Error, Pdu, Response, decode, encode};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

pub trait Link {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>>;
}

#[derive(Debug, Default)]
pub struct Bank {
    nodes: BTreeMap<u8, Node>,
}

impl Bank {
    pub fn new() -> Bank {
        Bank {
            nodes: BTreeMap::new(),
        }
    }

    pub fn add(&mut self, node: Node) {
        self.nodes.insert(node.unit(), node);
    }

    pub fn node(&self, unit: u8) -> Option<&Node> {
        self.nodes.get(&unit)
    }

    pub fn node_mut(&mut self, unit: u8) -> Option<&mut Node> {
        self.nodes.get_mut(&unit)
    }
}

impl Link for Bank {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        match decode(frame, Direction::Request) {
            Ok(adu) => {
                let tid = adu.tid;
                let unit = adu.unit;
                match adu.pdu {
                    Pdu::Request(req) => {
                        let node = self.nodes.get_mut(&unit)?;
                        let resp = node.handle(&req);
                        encode(&Adu {
                            tid,
                            unit,
                            pdu: Pdu::Response(resp),
                        })
                        .ok()
                    }
                    Pdu::Response(_) => None,
                }
            }
            Err(err) => {
                let code = match err {
                    Error::UnsupportedFunction(_) => 1,
                    Error::BadQuantity => 3,
                    _ => return None,
                };
                let (tid, unit, function) = header(frame)?;
                let function = function & 0x7f;
                if function == 0 || !self.nodes.contains_key(&unit) {
                    return None;
                }
                encode(&Adu {
                    tid,
                    unit,
                    pdu: Pdu::Response(Response::Exception { function, code }),
                })
                .ok()
            }
        }
    }
}

fn header(frame: &[u8]) -> Option<(u16, u8, u8)> {
    let hi = *frame.first()?;
    let lo = *frame.get(1)?;
    let unit = *frame.get(6)?;
    let function = *frame.get(7)?;
    Some((u16::from_be_bytes([hi, lo]), unit, function))
}
impl Link for Rc<RefCell<Bank>> {
    fn exchange(&mut self, frame: &[u8]) -> Option<Vec<u8>> {
        self.try_borrow_mut().ok()?.exchange(frame)
    }
}
