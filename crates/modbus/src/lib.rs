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
}

#[derive(Debug, PartialEq, Clone)]
pub enum Response {
    ReadHoldingRegisters { values: Vec<u16> },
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

fn get_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    let high = bytes.get(offset)?;
    let low = bytes.get(offset.checked_add(1)?)?;
    Some(u16::from_be_bytes([*high, *low]))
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

pub fn encode(adu: &Adu) -> Result<Vec<u8>, Error> {
    let pdu = match &adu.pdu {
        Pdu::Request(Request::ReadHoldingRegisters { addr, qty }) => {
            if *qty == 0 || *qty > 125 {
                return Err(Error::BadQuantity);
            }
            let mut pdu = Vec::new();
            pdu.push(3);
            pdu.extend_from_slice(&addr.to_be_bytes());
            pdu.extend_from_slice(&qty.to_be_bytes());
            pdu
        }
        Pdu::Response(Response::ReadHoldingRegisters { values }) => {
            let n = values.len();
            if n == 0 || n > 125 {
                return Err(Error::BadQuantity);
            }
            let byte_count = n.checked_mul(2).ok_or(Error::BadLength)?;
            let byte_count = u8::try_from(byte_count).map_err(|_| Error::BadLength)?;
            let mut pdu = Vec::new();
            pdu.push(3);
            pdu.push(byte_count);
            for value in values {
                pdu.extend_from_slice(&value.to_be_bytes());
            }
            pdu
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
    if function != 3 {
        return Err(Error::UnsupportedFunction(function));
    }
    let pdu = match direction {
        Direction::Request => {
            if bytes.len() != 12 {
                return Err(Error::BadLength);
            }
            let addr = get_u16(bytes, 8).ok_or(Error::Truncated)?;
            let qty = get_u16(bytes, 10).ok_or(Error::Truncated)?;
            if qty == 0 || qty > 125 {
                return Err(Error::BadQuantity);
            }
            Pdu::Request(Request::ReadHoldingRegisters { addr, qty })
        }
        Direction::Response => {
            let byte_count = *bytes.get(8).ok_or(Error::Truncated)?;
            let counted = bytes.len().checked_sub(9).ok_or(Error::BadLength)?;
            if byte_count % 2 != 0 || usize::from(byte_count) != counted {
                return Err(Error::BadLength);
            }
            let n = byte_count / 2;
            if n == 0 || n > 125 {
                return Err(Error::BadQuantity);
            }
            let mut values = Vec::with_capacity(usize::from(n));
            let mut offset = 9;
            for _ in 0..n {
                values.push(get_u16(bytes, offset).ok_or(Error::Truncated)?);
                offset = offset.checked_add(2).ok_or(Error::Truncated)?;
            }
            Pdu::Response(Response::ReadHoldingRegisters { values })
        }
    };
    Ok(Adu { tid, unit, pdu })
}
