mod framer;
pub use framer::Framer;

#[derive(Debug, PartialEq, Clone)]
pub struct Adu {
    pub tid: u16,
    pub unit: u8,
    pub pdu: Pdu,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Pdu {
    Request(Request),
    Response(Response),
}

#[derive(Debug, PartialEq, Clone)]
pub enum Request {
    ReadHoldingRegisters { addr: u16, qty: u16 },
    WriteSingleRegister { addr: u16, value: u16 },
    WriteMultipleRegisters { addr: u16, values: Vec<u16> },
}

#[derive(Debug, PartialEq, Clone)]
pub enum Response {
    ReadHoldingRegisters { values: Vec<u16> },
    WriteSingleRegister { addr: u16, value: u16 },
    WriteMultipleRegisters { addr: u16, qty: u16 },
    Exception { function: u8, code: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    Request,
    Response,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Truncated,
    BadProtocol,
    BadLength,
    UnsupportedFunction(u8),
    BadQuantity,
}

const MAX_READ_REGS: u16 = 125;
const MAX_WRITE_REGS: u16 = 123;

fn get_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let high = bytes.get(offset)?;
    let low = bytes.get(offset.checked_add(1)?)?;
    Some(u16::from_be_bytes([*high, *low]))
}

fn get_values(bytes: &[u8], mut offset: usize, n: usize) -> Result<Vec<u16>, Error> {
    let mut values = Vec::with_capacity(n);
    for _ in 0..n {
        values.push(get_u16(bytes, offset).ok_or(Error::Truncated)?);
        offset = offset.checked_add(2).ok_or(Error::Truncated)?;
    }
    Ok(values)
}

fn mbap(bytes: &[u8]) -> Result<(u16, u8), Error> {
    let protocol = get_u16(bytes, 2).ok_or(Error::Truncated)?;
    if protocol != 0 {
        return Err(Error::BadProtocol);
    }
    let length = get_u16(bytes, 4).ok_or(Error::Truncated)?;
    let counted = bytes.len().checked_sub(6).ok_or(Error::BadLength)?;
    if usize::from(length) != counted {
        return Err(Error::BadLength);
    }
    let tid = get_u16(bytes, 0).ok_or(Error::Truncated)?;
    let unit = *bytes.get(6).ok_or(Error::Truncated)?;
    Ok((tid, unit))
}

fn fc3_request(bytes: &[u8]) -> Result<Request, Error> {
    if bytes.len() != 12 {
        return Err(Error::BadLength);
    }
    let addr = get_u16(bytes, 8).ok_or(Error::Truncated)?;
    let qty = get_u16(bytes, 10).ok_or(Error::Truncated)?;
    if qty == 0 || qty > MAX_READ_REGS {
        return Err(Error::BadQuantity);
    }
    Ok(Request::ReadHoldingRegisters { addr, qty })
}

fn fc3_response(bytes: &[u8]) -> Result<Response, Error> {
    let byte_count = *bytes.get(8).ok_or(Error::Truncated)?;
    let counted = bytes.len().checked_sub(9).ok_or(Error::BadLength)?;
    if byte_count % 2 != 0 || usize::from(byte_count) != counted {
        return Err(Error::BadLength);
    }
    let n = usize::from(byte_count) / 2;
    if n == 0 || n > usize::from(MAX_READ_REGS) {
        return Err(Error::BadQuantity);
    }
    let values = get_values(bytes, 9, n)?;
    Ok(Response::ReadHoldingRegisters { values })
}

fn fc6(bytes: &[u8]) -> Result<(u16, u16), Error> {
    if bytes.len() != 12 {
        return Err(Error::BadLength);
    }
    let addr = get_u16(bytes, 8).ok_or(Error::Truncated)?;
    let value = get_u16(bytes, 10).ok_or(Error::Truncated)?;
    Ok((addr, value))
}

fn fc16_request(bytes: &[u8]) -> Result<Request, Error> {
    if bytes.len() < 13 {
        return Err(Error::BadLength);
    }
    let addr = get_u16(bytes, 8).ok_or(Error::Truncated)?;
    let qty = get_u16(bytes, 10).ok_or(Error::Truncated)?;
    let byte_count = *bytes.get(12).ok_or(Error::Truncated)?;
    let doubled = qty.checked_mul(2).ok_or(Error::BadLength)?;
    if u16::from(byte_count) != doubled {
        return Err(Error::BadLength);
    }
    let counted = bytes.len().checked_sub(13).ok_or(Error::BadLength)?;
    if usize::from(byte_count) != counted {
        return Err(Error::BadLength);
    }
    if qty == 0 || qty > MAX_WRITE_REGS {
        return Err(Error::BadQuantity);
    }
    let values = get_values(bytes, 13, usize::from(byte_count) / 2)?;
    Ok(Request::WriteMultipleRegisters { addr, values })
}

fn fc16_response(bytes: &[u8]) -> Result<Response, Error> {
    if bytes.len() != 12 {
        return Err(Error::BadLength);
    }
    let addr = get_u16(bytes, 8).ok_or(Error::Truncated)?;
    let qty = get_u16(bytes, 10).ok_or(Error::Truncated)?;
    if qty == 0 || qty > MAX_WRITE_REGS {
        return Err(Error::BadQuantity);
    }
    Ok(Response::WriteMultipleRegisters { addr, qty })
}

pub fn encode(adu: &Adu) -> Result<Vec<u8>, Error> {
    let pdu = match &adu.pdu {
        Pdu::Request(Request::ReadHoldingRegisters { addr, qty }) => {
            if *qty == 0 || *qty > MAX_READ_REGS {
                return Err(Error::BadQuantity);
            }
            let mut pdu = vec![3];
            pdu.extend_from_slice(&addr.to_be_bytes());
            pdu.extend_from_slice(&qty.to_be_bytes());
            pdu
        }
        Pdu::Request(Request::WriteSingleRegister { addr, value })
        | Pdu::Response(Response::WriteSingleRegister { addr, value }) => {
            let mut pdu = vec![6];
            pdu.extend_from_slice(&addr.to_be_bytes());
            pdu.extend_from_slice(&value.to_be_bytes());
            pdu
        }
        Pdu::Request(Request::WriteMultipleRegisters { addr, values }) => {
            let n = values.len();
            if n == 0 || n > usize::from(MAX_WRITE_REGS) {
                return Err(Error::BadQuantity);
            }
            let qty = u16::try_from(n).map_err(|_| Error::BadLength)?;
            let byte_count = n.checked_mul(2).ok_or(Error::BadLength)?;
            let byte_count = u8::try_from(byte_count).map_err(|_| Error::BadLength)?;
            let mut pdu = vec![16];
            pdu.extend_from_slice(&addr.to_be_bytes());
            pdu.extend_from_slice(&qty.to_be_bytes());
            pdu.push(byte_count);
            for value in values {
                pdu.extend_from_slice(&value.to_be_bytes());
            }
            pdu
        }
        Pdu::Response(Response::ReadHoldingRegisters { values }) => {
            let n = values.len();
            if n == 0 || n > usize::from(MAX_READ_REGS) {
                return Err(Error::BadQuantity);
            }
            let byte_count = n.checked_mul(2).ok_or(Error::BadLength)?;
            let byte_count = u8::try_from(byte_count).map_err(|_| Error::BadLength)?;
            let mut pdu = vec![3, byte_count];
            for value in values {
                pdu.extend_from_slice(&value.to_be_bytes());
            }
            pdu
        }
        Pdu::Response(Response::WriteMultipleRegisters { addr, qty }) => {
            if *qty == 0 || *qty > MAX_WRITE_REGS {
                return Err(Error::BadQuantity);
            }
            let mut pdu = vec![16];
            pdu.extend_from_slice(&addr.to_be_bytes());
            pdu.extend_from_slice(&qty.to_be_bytes());
            pdu
        }
        Pdu::Response(Response::Exception { function, code }) => {
            if *function == 0 || *function > 0x7F {
                return Err(Error::UnsupportedFunction(*function));
            }
            vec![*function | 0x80, *code]
        }
    };
    let length = pdu.len().checked_add(1).ok_or(Error::BadLength)?;
    let length = u16::try_from(length).map_err(|_| Error::BadLength)?;
    let mut out = Vec::with_capacity(pdu.len().checked_add(6).ok_or(Error::BadLength)?);
    out.extend_from_slice(&adu.tid.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&length.to_be_bytes());
    out.push(adu.unit);
    out.extend_from_slice(&pdu);
    Ok(out)
}

pub fn decode(bytes: &[u8], direction: Direction) -> Result<Adu, Error> {
    let min = match direction {
        Direction::Request => 8,
        Direction::Response => 9,
    };
    if bytes.len() < min {
        return Err(Error::Truncated);
    }
    let (tid, unit) = mbap(bytes)?;
    let function = *bytes.get(7).ok_or(Error::Truncated)?;
    if direction == Direction::Response && function & 0x80 != 0 {
        if bytes.len() != 9 {
            return Err(Error::BadLength);
        }
        let code = *bytes.get(8).ok_or(Error::Truncated)?;
        return Ok(Adu {
            tid,
            unit,
            pdu: Pdu::Response(Response::Exception {
                function: function & 0x7F,
                code,
            }),
        });
    }
    let pdu = match (direction, function) {
        (Direction::Request, 3) => Pdu::Request(fc3_request(bytes)?),
        (Direction::Response, 3) => Pdu::Response(fc3_response(bytes)?),
        (Direction::Request, 6) => {
            let (addr, value) = fc6(bytes)?;
            Pdu::Request(Request::WriteSingleRegister { addr, value })
        }
        (Direction::Response, 6) => {
            let (addr, value) = fc6(bytes)?;
            Pdu::Response(Response::WriteSingleRegister { addr, value })
        }
        (Direction::Request, 16) => Pdu::Request(fc16_request(bytes)?),
        (Direction::Response, 16) => Pdu::Response(fc16_response(bytes)?),
        (_, code) => return Err(Error::UnsupportedFunction(code)),
    };
    Ok(Adu { tid, unit, pdu })
}
