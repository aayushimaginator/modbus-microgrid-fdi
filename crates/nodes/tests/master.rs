use modbus::{Adu, Direction, Pdu, Request, decode};
use nodes::{Bank, Link, Master, Node};

fn unit(i: usize) -> u8 {
    u8::try_from(i + 1).unwrap()
}

fn bank_with(freqs: &[i16]) -> Bank {
    let mut b = Bank::new();
    for (i, &f) in freqs.iter().enumerate() {
        let mut n = Node::new(unit(i));
        n.set_measurements(f, 0);
        b.add(n);
    }
    b
}

fn sec(b: &Bank, u: u8) -> i16 {
    b.node(u).unwrap().secondary_mhz()
}

struct Tap {
    inner: Bank,
    seen: Vec<Adu>,
}

impl Link for Tap {
    fn exchange(&mut self, request: &[u8]) -> Option<Vec<u8>> {
        self.seen.push(decode(request, Direction::Request).unwrap());
        self.inner.exchange(request)
    }
}

#[test]
fn negative_feedback_integrates() {
    let mut b = bank_with(&[100, 100]);
    let mut m = Master::new(vec![1, 2], 1.0, 0.1, 5.0);
    m.poll(&mut b);
    assert_eq!((sec(&b, 1), sec(&b, 2)), (-10, -10));
    m.poll(&mut b);
    assert_eq!((sec(&b, 1), sec(&b, 2)), (-20, -20));
}

#[test]
fn opposite_errors_cancel_in_the_average() {
    let mut b = bank_with(&[100, -100]);
    let mut m = Master::new(vec![1, 2], 1.0, 0.1, 5.0);
    let r = m.poll(&mut b);
    assert_eq!(r.readings, vec![Some(100), Some(-100)]);
    assert_eq!(r.writes_ok, vec![true, true]);
    assert_eq!(r.secondary_mhz, 0);
    assert_eq!((sec(&b, 1), sec(&b, 2)), (0, 0));
}

#[test]
fn zero_error_holds_the_secondary() {
    let mut b = bank_with(&[0, 0]);
    let mut m = Master::new(vec![1, 2], 1.0, 0.1, 5.0);
    for _ in 0..20 {
        m.poll(&mut b);
    }
    assert_eq!((sec(&b, 1), sec(&b, 2)), (0, 0));
}

#[test]
fn secondary_is_clamped_against_windup() {
    let mut b = bank_with(&[2000, 2000]);
    let mut m = Master::new(vec![1, 2], 10.0, 0.1, 0.5);
    for _ in 0..50 {
        m.poll(&mut b);
    }
    assert_eq!((sec(&b, 1), sec(&b, 2)), (-500, -500));
}

#[test]
fn missing_node_is_skipped_not_fatal() {
    let mut b = bank_with(&[100, 100]);
    let mut m = Master::new(vec![1, 2, 9], 1.0, 0.1, 5.0);
    let r = m.poll(&mut b);
    assert_eq!(r.readings, vec![Some(100), Some(100), None]);
    assert_eq!(r.writes_ok, vec![true, true, false]);
    assert_eq!((sec(&b, 1), sec(&b, 2)), (-10, -10));
}

#[test]
fn poll_traffic_shape() {
    let mut t = Tap {
        inner: bank_with(&[100, 100]),
        seen: vec![],
    };
    let mut m = Master::new(vec![1, 2], 1.0, 0.1, 5.0);
    m.poll(&mut t);
    m.poll(&mut t);
    assert_eq!(t.seen.len(), 8);
    for round in t.seen.chunks(4) {
        for (i, a) in round[..2].iter().enumerate() {
            assert_eq!(a.unit, unit(i));
            assert!(matches!(
                a.pdu,
                Pdu::Request(Request::ReadHoldingRegisters { addr: 0, qty: 1 })
            ));
        }
        for (i, a) in round[2..].iter().enumerate() {
            assert_eq!(a.unit, unit(i));
            assert!(matches!(
                a.pdu,
                Pdu::Request(Request::WriteSingleRegister { addr: 2, .. })
            ));
        }
    }
    let mut tids: Vec<u16> = t.seen.iter().map(|a| a.tid).collect();
    tids.sort();
    tids.dedup();
    assert_eq!(tids.len(), 8);
}
