use modbus::{Adu, Direction, Error, Pdu, Response, decode, encode};

const REQ: Direction = Direction::Request;
const RESP: Direction = Direction::Response;
const BYTES: [u8; 9] = [0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x01, 0x83, 0x02];

fn adu(function: u8, code: u8) -> Adu {
    Adu {
        tid: 1,
        unit: 1,
        pdu: Pdu::Response(Response::Exception { function, code }),
    }
}

#[test]
fn encodes_exception() {
    assert_eq!(encode(&adu(3, 2)), Ok(BYTES.to_vec()));
}

#[test]
fn decodes_exception() {
    assert_eq!(decode(&BYTES, RESP), Ok(adu(3, 2)));
}

#[test]
fn roundtrip_for_each_function() {
    for (f, c) in [(3u8, 2u8), (6, 3), (16, 4)] {
        let bytes = encode(&adu(f, c)).unwrap();
        assert_eq!(bytes[7], f | 0x80);
        assert_eq!(decode(&bytes, RESP), Ok(adu(f, c)));
    }
}

#[test]
fn exception_for_unknown_function_still_decodes() {
    let mut b = BYTES;
    b[7] = 0xAB;
    b[8] = 1;
    assert_eq!(decode(&b, RESP), Ok(adu(0x2B, 1)));
}

#[test]
fn exception_bytes_are_not_a_request() {
    assert_eq!(decode(&BYTES, REQ), Err(Error::UnsupportedFunction(0x83)));
}

#[test]
fn exception_wrong_size() {
    let mut b = BYTES.to_vec();
    b.push(0);
    b[5] = 4;
    assert_eq!(decode(&b, RESP), Err(Error::BadLength));
}

#[test]
fn truncated_exception() {
    assert_eq!(decode(&BYTES[..8], RESP), Err(Error::Truncated));
}

#[test]
fn encode_rejects_bad_function() {
    assert_eq!(encode(&adu(0x83, 2)), Err(Error::UnsupportedFunction(0x83)));
    assert_eq!(encode(&adu(0, 2)), Err(Error::UnsupportedFunction(0)));
}
