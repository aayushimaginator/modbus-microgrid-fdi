use modbus::{Adu, Direction, Pdu, Request, decode, encode};

const BYTES: [u8; 12] = [
    0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A,
];

fn adu() -> Adu {
    Adu {
        tid: 1,
        unit: 1,
        pdu: Pdu::Request(Request::ReadHoldingRegisters { addr: 0, qty: 10 }),
    }
}

#[test]
fn encodes_fc3_request() {
    assert_eq!(encode(&adu()), Ok(BYTES.to_vec()));
}

#[test]
fn decodes_fc3_request() {
    assert_eq!(decode(&BYTES, Direction::Request), Ok(adu()));
}

#[test]
fn truncated_frame_is_an_error_not_a_panic() {
    assert!(decode(&BYTES[..5], Direction::Request).is_err());
}
