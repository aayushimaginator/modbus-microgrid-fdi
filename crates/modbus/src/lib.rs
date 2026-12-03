#[derive(Debug, PartialEq, Clone)]
pub struct Adu {
    pub tid: u16,
    pub unit: u8,
    pub req: Request,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Request {
    ReadHoldingRegisters { addr: u16, qty: u16 },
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

pub fn encode(adu: &Adu) -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.extend_from_slice(&adu.tid.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&6u16.to_be_bytes());
    out.push(adu.unit);
    out.push(3);
    match &adu.req {
        Request::ReadHoldingRegisters { addr, qty } => {
            out.extend_from_slice(&addr.to_be_bytes());
            out.extend_from_slice(&qty.to_be_bytes());
        }
    }
    out
}

pub fn decode(bytes: &[u8]) -> Result<Adu, Error> {
    if bytes.len() < 8 {
        return Err(Error::Truncated);
    }

    let protocol = get_u16(bytes, 2).ok_or(Error::Truncated)?;
    if protocol != 0 {
        return Err(Error::BadProtocol);
    }

    let length = get_u16(bytes, 4).ok_or(Error::Truncated)?;
    let counted = bytes.len().checked_sub(6).ok_or(Error::BadLength)?;
    if length as usize != counted {
        return Err(Error::BadLength);
    }

    let function = *bytes.get(7).ok_or(Error::Truncated)?;
    if function != 3 {
        return Err(Error::UnsupportedFunction(function));
    }

    if bytes.len() != 12 {
        return Err(Error::BadLength);
    }

    let tid = get_u16(bytes, 0).ok_or(Error::Truncated)?;
    let unit = *bytes.get(6).ok_or(Error::Truncated)?;
    let addr = get_u16(bytes, 8).ok_or(Error::Truncated)?;
    let qty = get_u16(bytes, 10).ok_or(Error::Truncated)?;

    if qty == 0 || qty > 125 {
        return Err(Error::BadQuantity);
    }

    Ok(Adu {
        tid,
        unit,
        req: Request::ReadHoldingRegisters { addr, qty },
    })
}
