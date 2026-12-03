use crate::{Error, get_u16};

const HEADER_LEN: usize = 6;
const MAX_LENGTH: u16 = 254;

#[derive(Debug, Default)]
pub struct Framer {
    buf: Vec<u8>,
}

impl Framer {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, Error> {
        if self.buf.len() >= 4 {
            let protocol = get_u16(&self.buf, 2).ok_or(Error::Truncated)?;
            if protocol != 0 {
                return Err(Error::BadProtocol);
            }
        }
        if self.buf.len() < HEADER_LEN {
            return Ok(None);
        }
        let length = get_u16(&self.buf, 4).ok_or(Error::Truncated)?;
        if !(2..=MAX_LENGTH).contains(&length) {
            return Err(Error::BadLength);
        }
        let total = usize::from(length)
            .checked_add(HEADER_LEN)
            .ok_or(Error::BadLength)?;
        if self.buf.len() < total {
            return Ok(None);
        }
        Ok(Some(self.buf.drain(..total).collect()))
    }
}
