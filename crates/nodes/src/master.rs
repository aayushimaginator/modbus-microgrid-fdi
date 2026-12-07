use crate::{Link, from_raw, mhz_to_omega, omega_to_mhz, to_raw};
use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use std::f64::consts::PI;

#[derive(Debug, Clone, PartialEq)]
pub struct PollReport {
    pub readings: Vec<Option<i16>>,
    pub writes_ok: Vec<bool>,
    pub secondary_mhz: i16,
}

pub struct Master {
    units: Vec<u8>,
    ki: f64,
    period_s: f64,
    limit: f64,
    sec_omega: f64,
    next_tid: u16,
}

impl Master {
    pub fn new(units: Vec<u8>, ki: f64, period_s: f64, limit_hz: f64) -> Master {
        Master {
            units,
            ki,
            period_s,
            limit: limit_hz * 2.0 * PI,
            sec_omega: 0.0,
            next_tid: 1,
        }
    }

    pub fn poll(&mut self, link: &mut dyn Link) -> PollReport {
        let mut readings = Vec::new();
        for &unit in &self.units {
            let reading = if let Some(Adu {
                pdu: Pdu::Response(Response::ReadHoldingRegisters { values }),
                ..
            }) = roundtrip(
                link,
                &mut self.next_tid,
                unit,
                Request::ReadHoldingRegisters { addr: 0, qty: 1 },
            ) {
                if let [v] = values.as_slice() {
                    Some(from_raw(*v))
                } else {
                    None
                }
            } else {
                None
            };
            readings.push(reading);
        }

        let (sum, count) = readings
            .iter()
            .flatten()
            .fold((0.0, 0.0), |(s, c), &v| (s + mhz_to_omega(v), c + 1.0));
        if count > 0.0 {
            self.sec_omega -= self.ki * self.period_s * (sum / count);
            let limit = self.limit.abs();
            if !limit.is_nan() {
                self.sec_omega = self.sec_omega.clamp(-limit, limit);
            }
        }

        let mhz = omega_to_mhz(self.sec_omega);
        let value = to_raw(mhz);
        let mut writes_ok = Vec::new();
        for &unit in &self.units {
            let ok = if let Some(adu) = roundtrip(
                link,
                &mut self.next_tid,
                unit,
                Request::WriteSingleRegister { addr: 2, value },
            ) {
                adu.pdu == Pdu::Response(Response::WriteSingleRegister { addr: 2, value })
            } else {
                false
            };
            writes_ok.push(ok);
        }

        PollReport {
            readings,
            writes_ok,
            secondary_mhz: mhz,
        }
    }
}

fn roundtrip(link: &mut dyn Link, next_tid: &mut u16, unit: u8, req: Request) -> Option<Adu> {
    let tid = *next_tid;
    *next_tid = next_tid.wrapping_add(1);
    let frame = encode(&Adu {
        tid,
        unit,
        pdu: Pdu::Request(req),
    })
    .ok()?;
    let reply = link.exchange(&frame)?;
    let adu = decode(&reply, Direction::Response).ok()?;
    if adu.tid != tid || adu.unit != unit {
        return None;
    }
    Some(adu)
}
