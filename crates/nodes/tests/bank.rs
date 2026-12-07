use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::{Bank, Link, Node};

fn raw(x: i16) -> u16 {
    u16::from_be_bytes(x.to_be_bytes())
}

fn bank() -> Bank {
    let mut b = Bank::new();
    let mut n1 = Node::new(1);
    n1.set_measurements(100, 200);
    let mut n2 = Node::new(2);
    n2.set_measurements(-5, 7);
    b.add(n1);
    b.add(n2);
    b
}

fn raw_frame(tid: u16, unit: u8, pdu: &[u8]) -> Vec<u8> {
    let len = u16::try_from(pdu.len() + 1).expect("short pdu");
    let mut f = Vec::new();
    f.extend_from_slice(&tid.to_be_bytes());
    f.extend_from_slice(&[0, 0]);
    f.extend_from_slice(&len.to_be_bytes());
    f.push(unit);
    f.extend_from_slice(pdu);
    f
}

fn send(link: &mut dyn Link, frame: &[u8]) -> Option<Adu> {
    let r = link.exchange(frame)?;
    Some(decode(&r, Direction::Response).expect("reply decodes"))
}

fn ask(link: &mut dyn Link, tid: u16, unit: u8, req: Request) -> Option<Adu> {
    let frame = encode(&Adu {
        tid,
        unit,
        pdu: Pdu::Request(req),
    })
    .expect("encode");
    send(link, &frame)
}

fn ok(tid: u16, unit: u8, resp: Response) -> Option<Adu> {
    Some(Adu {
        tid,
        unit,
        pdu: Pdu::Response(resp),
    })
}

fn read(addr: u16, qty: u16) -> Request {
    Request::ReadHoldingRegisters { addr, qty }
}

#[test]
fn read_is_routed_by_unit_id() {
    let mut b = bank();
    assert_eq!(
        ask(&mut b, 1, 1, read(0, 2)),
        ok(
            1,
            1,
            Response::ReadHoldingRegisters {
                values: vec![100, 200]
            }
        )
    );
    assert_eq!(
        ask(&mut b, 2, 2, read(0, 2)),
        ok(
            2,
            2,
            Response::ReadHoldingRegisters {
                values: vec![raw(-5), 7]
            }
        )
    );
}

#[test]
fn tid_is_echoed() {
    let mut b = bank();
    assert_eq!(
        ask(&mut b, 0xBEEF, 1, read(1, 1)),
        ok(
            0xBEEF,
            1,
            Response::ReadHoldingRegisters { values: vec![200] }
        )
    );
}

#[test]
fn fc6_writes_only_the_addressed_node() {
    let mut b = bank();
    let req = Request::WriteSingleRegister {
        addr: 2,
        value: 1234,
    };
    assert_eq!(
        ask(&mut b, 3, 1, req),
        ok(
            3,
            1,
            Response::WriteSingleRegister {
                addr: 2,
                value: 1234
            }
        )
    );
    assert_eq!(b.node(1).map(Node::secondary_mhz), Some(1234));
    assert_eq!(b.node(2).map(Node::secondary_mhz), Some(0));
}

#[test]
fn fc16_writes_the_secondary_register() {
    let mut b = bank();
    let req = Request::WriteMultipleRegisters {
        addr: 2,
        values: vec![raw(-40)],
    };
    assert_eq!(
        ask(&mut b, 4, 2, req),
        ok(4, 2, Response::WriteMultipleRegisters { addr: 2, qty: 1 })
    );
    assert_eq!(b.node(2).map(Node::secondary_mhz), Some(-40));
}

#[test]
fn unknown_unit_gets_no_reply() {
    let mut b = bank();
    assert_eq!(ask(&mut b, 1, 9, read(0, 1)), None);
}

#[test]
fn garbage_gets_no_reply() {
    let mut b = bank();
    let mut truncated = encode(&Adu {
        tid: 1,
        unit: 1,
        pdu: Pdu::Request(read(0, 1)),
    })
    .expect("encode");
    truncated.pop();
    let bad_protocol = vec![0, 5, 0, 1, 0, 6, 1, 3, 0, 0, 0, 1];
    for frame in [
        vec![],
        vec![1, 2, 3],
        vec![0xFF; 20],
        truncated,
        bad_protocol,
    ] {
        assert_eq!(send(&mut b, &frame), None);
    }
}

#[test]
fn unsupported_function_on_known_unit_is_exception_1() {
    let mut b = bank();
    let frame = raw_frame(7, 1, &[1, 0, 0, 0, 8]);
    assert_eq!(
        send(&mut b, &frame),
        ok(
            7,
            1,
            Response::Exception {
                function: 1,
                code: 1
            }
        )
    );
}

#[test]
fn unsupported_function_on_unknown_unit_is_silent() {
    let mut b = bank();
    let frame = raw_frame(7, 9, &[1, 0, 0, 0, 8]);
    assert_eq!(send(&mut b, &frame), None);
}

#[test]
fn node_exceptions_pass_through() {
    let mut b = bank();
    assert_eq!(
        ask(&mut b, 5, 1, read(2, 2)),
        ok(
            5,
            1,
            Response::Exception {
                function: 3,
                code: 2
            }
        )
    );
    let req = Request::WriteSingleRegister { addr: 0, value: 1 };
    assert_eq!(
        ask(&mut b, 6, 1, req),
        ok(
            6,
            1,
            Response::Exception {
                function: 6,
                code: 2
            }
        )
    );
}

#[test]
fn oversize_read_is_illegal_data_value() {
    let mut b = bank();
    let frame = raw_frame(4, 1, &[3, 0, 0, 0, 126]);
    assert_eq!(
        send(&mut b, &frame),
        ok(
            4,
            1,
            Response::Exception {
                function: 3,
                code: 3
            }
        )
    );
}

#[test]
fn node_mut_feeds_measurements_and_add_replaces() {
    let mut b = bank();
    assert!(b.node_mut(9).is_none());
    if let Some(n) = b.node_mut(1) {
        n.set_measurements(-1, 55);
    }
    assert_eq!(
        ask(&mut b, 1, 1, read(0, 2)),
        ok(
            1,
            1,
            Response::ReadHoldingRegisters {
                values: vec![raw(-1), 55]
            }
        )
    );
    b.add(Node::new(1));
    assert_eq!(
        ask(&mut b, 2, 1, read(0, 2)),
        ok(2, 1, Response::ReadHoldingRegisters { values: vec![0, 0] })
    );
}
