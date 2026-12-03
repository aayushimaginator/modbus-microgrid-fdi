use modbus::{Direction, Error, Framer, decode};

const A: [u8; 12] = [
    0x00, 0x01, 0x00, 0x00, 0x00, 0x06, 0x01, 0x03, 0x00, 0x00, 0x00, 0x0A,
];
const B: [u8; 9] = [0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x01, 0x83, 0x02];

#[test]
fn whole_frame() {
    let mut f = Framer::default();
    f.push(&A);
    assert_eq!(f.next_frame(), Ok(Some(A.to_vec())));
    assert_eq!(f.next_frame(), Ok(None));
}

#[test]
fn two_frames_in_one_read() {
    let mut f = Framer::default();
    f.push(&[A.as_slice(), B.as_slice()].concat());
    assert_eq!(f.next_frame(), Ok(Some(A.to_vec())));
    assert_eq!(f.next_frame(), Ok(Some(B.to_vec())));
    assert_eq!(f.next_frame(), Ok(None));
}

#[test]
fn byte_by_byte() {
    let mut f = Framer::default();
    for (i, byte) in A.iter().enumerate() {
        f.push(&[*byte]);
        let got = f.next_frame().unwrap();
        if i + 1 < A.len() {
            assert_eq!(got, None);
        } else {
            assert_eq!(got, Some(A.to_vec()));
        }
    }
}

#[test]
fn split_inside_the_header() {
    let mut f = Framer::default();
    f.push(&A[..3]);
    assert_eq!(f.next_frame(), Ok(None));
    f.push(&A[3..]);
    assert_eq!(f.next_frame(), Ok(Some(A.to_vec())));
}

#[test]
fn partial_next_frame_is_kept() {
    let mut f = Framer::default();
    f.push(&[A.as_slice(), &B[..4]].concat());
    assert_eq!(f.next_frame(), Ok(Some(A.to_vec())));
    assert_eq!(f.next_frame(), Ok(None));
    f.push(&B[4..]);
    assert_eq!(f.next_frame(), Ok(Some(B.to_vec())));
}

#[test]
fn bad_protocol_is_detected_after_four_bytes() {
    let mut f = Framer::default();
    f.push(&[0x00, 0x01, 0x00, 0x05]);
    assert_eq!(f.next_frame(), Err(Error::BadProtocol));
}

#[test]
fn absurd_lengths_are_rejected() {
    for len in [0u8, 1, 255] {
        let mut f = Framer::default();
        f.push(&[0x00, 0x01, 0x00, 0x00, 0x00, len]);
        assert_eq!(f.next_frame(), Err(Error::BadLength));
    }
}

#[test]
fn max_size_frame_is_accepted() {
    let mut v = vec![0x00, 0x01, 0x00, 0x00, 0x00, 254];
    v.resize(260, 0);
    let mut f = Framer::default();
    f.push(&v);
    assert_eq!(f.next_frame(), Ok(Some(v)));
}

#[test]
fn framer_output_feeds_decode() {
    let mut f = Framer::default();
    f.push(&A);
    let frame = f.next_frame().unwrap().unwrap();
    assert!(decode(&frame, Direction::Request).is_ok());
}
