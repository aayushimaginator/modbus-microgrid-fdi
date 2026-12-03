use modbus::{Adu, Direction, Error, Pdu, Request, Response, decode, encode};

const REQ: Direction = Direction::Request;
const RESP: Direction = Direction::Response;
const FC6: [u8; 12] = [
    0x00, 0x02, 0x00, 0x00, 0x00, 0x06, 0x01, 0x06, 0x00, 0x01, 0x01, 0xF4,
];
const FC16_REQ: [u8; 17] = [
    0x00, 0x03, 0x00, 0x00, 0x00, 0x0B, 0x01, 0x10, 0x00, 0x10, 0x00, 0x02, 0x04, 0x00, 0x01, 0x01,
    0xF4,
];
const FC16_RESP: [u8; 12] = [
    0x00, 0x03, 0x00, 0x00, 0x00, 0x06, 0x01, 0x10, 0x00, 0x10, 0x00, 0x02,
];

fn adu(tid: u16, pdu: Pdu) -> Adu {
    Adu { tid, unit: 1, pdu }
}

fn fc16_frame(qty: u16) -> Vec<u8> {
    let n = usize::from(qty);
    let mut v = vec![0x00, 0x03, 0x00, 0x00];
    v.extend_from_slice(&(7 + 2 * qty).to_be_bytes());
    v.extend_from_slice(&[0x01, 0x10, 0x00, 0x10]);
    v.extend_from_slice(&qty.to_be_bytes());
    v.push(u8::try_from(2 * n).unwrap());
    v.resize(v.len() + 2 * n, 0);
    v
}

#[test]
fn fc6_request() {
    let a = adu(
        2,
        Pdu::Request(Request::WriteSingleRegister {
            addr: 1,
            value: 500,
        }),
    );
    assert_eq!(encode(&a), Ok(FC6.to_vec()));
    assert_eq!(decode(&FC6, REQ), Ok(a));
}

#[test]
fn fc6_response_echoes_request_bytes() {
    let a = adu(
        2,
        Pdu::Response(Response::WriteSingleRegister {
            addr: 1,
            value: 500,
        }),
    );
    assert_eq!(encode(&a), Ok(FC6.to_vec()));
    assert_eq!(decode(&FC6, RESP), Ok(a));
}

#[test]
fn same_bytes_decode_differently_by_direction() {
    assert_ne!(decode(&FC6, REQ), decode(&FC6, RESP));
}

#[test]
fn fc16_request() {
    let a = adu(
        3,
        Pdu::Request(Request::WriteMultipleRegisters {
            addr: 0x10,
            values: vec![1, 500],
        }),
    );
    assert_eq!(encode(&a), Ok(FC16_REQ.to_vec()));
    assert_eq!(decode(&FC16_REQ, REQ), Ok(a));
}

#[test]
fn fc16_response() {
    let a = adu(
        3,
        Pdu::Response(Response::WriteMultipleRegisters { addr: 0x10, qty: 2 }),
    );
    assert_eq!(encode(&a), Ok(FC16_RESP.to_vec()));
    assert_eq!(decode(&FC16_RESP, RESP), Ok(a));
}

#[test]
fn fc16_max_quantity_roundtrip() {
    let a = adu(
        9,
        Pdu::Request(Request::WriteMultipleRegisters {
            addr: 0,
            values: vec![0xABCD; 123],
        }),
    );
    let bytes = encode(&a).unwrap();
    assert_eq!(decode(&bytes, REQ), Ok(a));
}

#[test]
fn fc16_encode_rejects_bad_quantity() {
    for n in [0usize, 124] {
        let a = adu(
            1,
            Pdu::Request(Request::WriteMultipleRegisters {
                addr: 0,
                values: vec![0; n],
            }),
        );
        assert_eq!(encode(&a), Err(Error::BadQuantity));
    }
    for q in [0u16, 124] {
        let a = adu(
            1,
            Pdu::Response(Response::WriteMultipleRegisters { addr: 0, qty: q }),
        );
        assert_eq!(encode(&a), Err(Error::BadQuantity));
    }
}

#[test]
fn fc16_byte_count_mismatch() {
    let mut b = FC16_REQ;
    b[12] = 2;
    assert_eq!(decode(&b, REQ), Err(Error::BadLength));
}

#[test]
fn fc16_request_quantity_range_on_decode() {
    for q in [0u16, 124] {
        assert_eq!(decode(&fc16_frame(q), REQ), Err(Error::BadQuantity));
    }
    assert!(decode(&fc16_frame(123), REQ).is_ok());
}

#[test]
fn fc16_response_quantity_range_on_decode() {
    for q in [0u8, 124] {
        let mut b = FC16_RESP;
        b[11] = q;
        assert_eq!(decode(&b, RESP), Err(Error::BadQuantity));
    }
}

#[test]
fn fc6_wrong_size() {
    let mut b = FC6[..11].to_vec();
    b[5] = 5;
    assert_eq!(decode(&b, REQ), Err(Error::BadLength));
}

#[test]
fn fc16_request_too_short() {
    let mut b = FC16_REQ[..12].to_vec();
    b[5] = 6;
    assert_eq!(decode(&b, REQ), Err(Error::BadLength));
}
