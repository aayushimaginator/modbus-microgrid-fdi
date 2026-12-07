mod master;
pub use master::{Master, PollReport};
mod bank;
pub use bank::{Bank, Link};
use modbus::{Request, Response};
use std::f64::consts::PI;

#[derive(Debug, Clone)]
pub struct Node {
    unit: u8,
    regs: [u16; 3],
}

fn to_raw(x: i16) -> u16 {
    u16::from_be_bytes(x.to_be_bytes())
}

fn from_raw(x: u16) -> i16 {
    i16::from_be_bytes(x.to_be_bytes())
}

fn to_i16(x: f64) -> i16 {
    x.round() as i16
}

impl Node {
    pub fn new(unit: u8) -> Node {
        Node { unit, regs: [0; 3] }
    }

    pub fn unit(&self) -> u8 {
        self.unit
    }

    pub fn set_measurements(&mut self, freq_mhz: i16, power_milli: i16) {
        self.regs[0] = to_raw(freq_mhz);
        self.regs[1] = to_raw(power_milli);
    }

    pub fn secondary_mhz(&self) -> i16 {
        from_raw(self.regs[2])
    }

    pub fn handle(&mut self, req: &Request) -> Response {
        match req {
            Request::ReadHoldingRegisters { addr, qty } => {
                if *qty == 0 {
                    Response::Exception {
                        function: 3,
                        code: 3,
                    }
                } else {
                    match addr.checked_add(*qty) {
                        Some(end) if end <= 3 => {
                            let values = self
                                .regs
                                .iter()
                                .skip(usize::from(*addr))
                                .take(usize::from(*qty))
                                .copied()
                                .collect();
                            Response::ReadHoldingRegisters { values }
                        }
                        _ => Response::Exception {
                            function: 3,
                            code: 2,
                        },
                    }
                }
            }
            Request::WriteSingleRegister { addr, value } => {
                if *addr == 2 {
                    self.regs[2] = *value;
                    Response::WriteSingleRegister {
                        addr: *addr,
                        value: *value,
                    }
                } else {
                    Response::Exception {
                        function: 6,
                        code: 2,
                    }
                }
            }
            Request::WriteMultipleRegisters { addr, values } => {
                if values.is_empty() {
                    Response::Exception {
                        function: 16,
                        code: 3,
                    }
                } else if *addr == 2 && values.len() == 1 {
                    self.regs[2] = values[0];
                    Response::WriteMultipleRegisters {
                        addr: *addr,
                        qty: 1,
                    }
                } else {
                    Response::Exception {
                        function: 16,
                        code: 2,
                    }
                }
            }
        }
    }
}

pub fn omega_to_mhz(omega: f64) -> i16 {
    to_i16(omega / (2.0 * PI) * 1000.0)
}

pub fn mhz_to_omega(mhz: i16) -> f64 {
    f64::from(mhz) / 1000.0 * (2.0 * PI)
}

pub fn pu_to_milli(p: f64) -> i16 {
    to_i16(p * 1000.0)
}

pub fn milli_to_pu(m: i16) -> f64 {
    f64::from(m) / 1000.0
}
