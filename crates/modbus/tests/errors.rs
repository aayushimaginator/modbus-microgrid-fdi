use modbus::{Adu, Direction, Error, Pdu, Request, decode, encode};

const REQ: Direction = Direction::Request;
const GOOD: [u8; 12] = [
    0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A,
];

fn with(i: usize, v: u8) -> [u8; 12] {
    let mut b = GOOD;
    b[i] = v;
    b
}

fn qty(q: u16) -> [u8; 12] {
    let mut b = GOOD;
    b[10..12].copy_from_slice(&q.to_be_bytes());
    b
}

#[test]
fn nonzero_protocol_id() {
    assert_eq!(decode(&with(3, 1), REQ), Err(Error::BadProtocol));
}

#[test]
fn length_field_mismatch() {
    assert_eq!(decode(&with(5, 7), REQ), Err(Error::BadLength));
}

#[test]
fn unsupported_function_code() {
    assert_eq!(
        decode(&with(7, 0x2B), REQ),
        Err(Error::UnsupportedFunction(0x2B))
    );
}

#[test]
fn trailing_byte_with_consistent_length() {
    let mut v = GOOD.to_vec();
    v.push(0);
    v[5] = 7;
    assert_eq!(decode(&v, REQ), Err(Error::BadLength));
}

#[test]
fn quantity_out_of_range_rejected() {
    assert_eq!(decode(&qty(0), REQ), Err(Error::BadQuantity));
    assert_eq!(decode(&qty(126), REQ), Err(Error::BadQuantity));
}

#[test]
fn quantity_bounds_accepted() {
    assert!(decode(&qty(1), REQ).is_ok());
    assert!(decode(&qty(125), REQ).is_ok());
}

#[test]
fn encode_rejects_out_of_range_request_quantity() {
    for q in [0u16, 126] {
        let a = Adu {
            tid: 1,
            unit: 1,
            pdu: Pdu::Request(Request::ReadHoldingRegisters { addr: 0, qty: q }),
        };
        assert_eq!(encode(&a), Err(Error::BadQuantity));
    }
}
