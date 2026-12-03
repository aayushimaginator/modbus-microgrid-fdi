use modbus::{Adu, Direction, Error, Pdu, Response, decode, encode};

const RESP: Direction = Direction::Response;
const BYTES: [u8; 13] = [
    0x00, 0x01, 0x00, 0x00, 0x00, 0x07, 0x01, 0x03, 0x04, 0x00, 0x01, 0x01, 0xF4,
];
const REQUEST_BYTES: [u8; 12] = [
    0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A,
];

fn adu(values: Vec<u16>) -> Adu {
    Adu {
        tid: 1,
        unit: 1,
        pdu: Pdu::Response(Response::ReadHoldingRegisters { values }),
    }
}

#[test]
fn encodes_fc3_response() {
    assert_eq!(encode(&adu(vec![1, 500])), Ok(BYTES.to_vec()));
}

#[test]
fn decodes_fc3_response() {
    assert_eq!(decode(&BYTES, RESP), Ok(adu(vec![1, 500])));
}

#[test]
fn roundtrip_at_max_size() {
    let a = adu(vec![0xFFFF; 125]);
    let bytes = encode(&a).unwrap();
    assert_eq!(decode(&bytes, RESP), Ok(a));
}

#[test]
fn encode_rejects_empty_and_oversized() {
    assert_eq!(encode(&adu(vec![])), Err(Error::BadQuantity));
    assert_eq!(encode(&adu(vec![0; 126])), Err(Error::BadQuantity));
}

#[test]
fn byte_count_mismatch() {
    let mut b = BYTES;
    b[8] = 2;
    assert_eq!(decode(&b, RESP), Err(Error::BadLength));
}

#[test]
fn odd_byte_count() {
    let b = [
        0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x03, 0x00, 0x01, 0x01,
    ];
    assert_eq!(decode(&b, RESP), Err(Error::BadLength));
}

#[test]
fn zero_registers() {
    let b = [0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x01, 0x03, 0x00];
    assert_eq!(decode(&b, RESP), Err(Error::BadQuantity));
}

#[test]
fn truncated_response() {
    assert_eq!(decode(&BYTES[..8], RESP), Err(Error::Truncated));
}

#[test]
fn request_bytes_are_not_a_valid_response() {
    assert_eq!(decode(&REQUEST_BYTES, RESP), Err(Error::BadLength));
}
