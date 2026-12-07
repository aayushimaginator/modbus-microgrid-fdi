use modbus::{Adu, Direction, Pdu, Request, Response, decode, encode};
use nodes::{Bank, Link, Node};
use std::cell::RefCell;
use std::rc::Rc;

fn read_freq(link: &mut dyn Link) -> Option<Adu> {
    let frame = encode(&Adu {
        tid: 1,
        unit: 1,
        pdu: Pdu::Request(Request::ReadHoldingRegisters { addr: 0, qty: 1 }),
    })
    .expect("encode");
    let reply = link.exchange(&frame)?;
    Some(decode(&reply, Direction::Response).expect("decode"))
}

fn freq_reply(v: u16) -> Option<Adu> {
    Some(Adu {
        tid: 1,
        unit: 1,
        pdu: Pdu::Response(Response::ReadHoldingRegisters { values: vec![v] }),
    })
}

#[test]
fn two_handles_see_the_same_bank() {
    let shared = Rc::new(RefCell::new(Bank::new()));
    shared.borrow_mut().add(Node::new(1));
    let mut wire = Rc::clone(&shared);
    assert_eq!(read_freq(&mut wire), freq_reply(0));
    if let Some(n) = shared.borrow_mut().node_mut(1) {
        n.set_measurements(42, 0);
    }
    assert_eq!(read_freq(&mut wire), freq_reply(42));
}

#[test]
fn busy_bank_gives_no_reply_instead_of_panicking() {
    let shared = Rc::new(RefCell::new(Bank::new()));
    shared.borrow_mut().add(Node::new(1));
    let mut wire = Rc::clone(&shared);
    let guard = shared.borrow_mut();
    assert_eq!(read_freq(&mut wire), None);
    drop(guard);
    assert_eq!(read_freq(&mut wire), freq_reply(0));
}
