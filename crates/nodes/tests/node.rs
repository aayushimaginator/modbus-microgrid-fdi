use modbus::{Request, Response};
use nodes::{Node, mhz_to_omega, milli_to_pu, omega_to_mhz, pu_to_milli};
use std::f64::consts::PI;

fn raw(x: i16) -> u16 {
    u16::from_be_bytes(x.to_be_bytes())
}

fn read(n: &mut Node, addr: u16, qty: u16) -> Response {
    n.handle(&Request::ReadHoldingRegisters { addr, qty })
}

fn values(v: Vec<u16>) -> Response {
    Response::ReadHoldingRegisters { values: v }
}

fn exc(function: u8, code: u8) -> Response {
    Response::Exception { function, code }
}

fn write6(n: &mut Node, addr: u16, value: u16) -> Response {
    n.handle(&Request::WriteSingleRegister { addr, value })
}

#[test]
fn fresh_node_reads_zeros() {
    let mut n = Node::new(3);
    assert_eq!(n.unit(), 3);
    assert_eq!(read(&mut n, 0, 3), values(vec![0, 0, 0]));
}

#[test]
fn measurements_appear_in_registers() {
    let mut n = Node::new(1);
    n.set_measurements(-250, 1500);
    assert_eq!(read(&mut n, 0, 2), values(vec![raw(-250), 1500]));
    assert_eq!(read(&mut n, 1, 1), values(vec![1500]));
}

#[test]
fn read_past_the_map_is_illegal_address() {
    let mut n = Node::new(1);
    assert_eq!(read(&mut n, 2, 2), exc(3, 2));
    assert_eq!(read(&mut n, 3, 1), exc(3, 2));
    assert_eq!(read(&mut n, 0, 4), exc(3, 2));
}

#[test]
fn read_zero_quantity_is_illegal_value() {
    assert_eq!(read(&mut Node::new(1), 0, 0), exc(3, 3));
}

#[test]
fn fc6_writes_the_secondary_register() {
    let mut n = Node::new(1);
    let r = write6(&mut n, 2, raw(-120));
    assert_eq!(
        r,
        Response::WriteSingleRegister {
            addr: 2,
            value: raw(-120)
        }
    );
    assert_eq!(n.secondary_mhz(), -120);
}

#[test]
fn fc6_to_read_only_or_unmapped_is_rejected() {
    let mut n = Node::new(1);
    for addr in [0u16, 1, 3] {
        assert_eq!(write6(&mut n, addr, 77), exc(6, 2));
    }
    assert_eq!(read(&mut n, 0, 3), values(vec![0, 0, 0]));
}

#[test]
fn fc16_writes_a_single_secondary_register() {
    let mut n = Node::new(1);
    let r = n.handle(&Request::WriteMultipleRegisters {
        addr: 2,
        values: vec![500],
    });
    assert_eq!(r, Response::WriteMultipleRegisters { addr: 2, qty: 1 });
    assert_eq!(n.secondary_mhz(), 500);
}

#[test]
fn fc16_touching_a_read_only_register_is_atomic() {
    let mut n = Node::new(1);
    n.set_measurements(10, 20);
    write6(&mut n, 2, 7);
    let r = n.handle(&Request::WriteMultipleRegisters {
        addr: 1,
        values: vec![9, 9],
    });
    assert_eq!(r, exc(16, 2));
    assert_eq!(read(&mut n, 0, 3), values(vec![10, 20, 7]));
}

#[test]
fn fc16_past_the_end_and_empty() {
    let mut n = Node::new(1);
    let past = n.handle(&Request::WriteMultipleRegisters {
        addr: 2,
        values: vec![1, 2],
    });
    assert_eq!(past, exc(16, 2));
    let empty = n.handle(&Request::WriteMultipleRegisters {
        addr: 2,
        values: vec![],
    });
    assert_eq!(empty, exc(16, 3));
    assert_eq!(n.secondary_mhz(), 0);
}

#[test]
fn measurements_do_not_touch_the_secondary() {
    let mut n = Node::new(1);
    write6(&mut n, 2, 42);
    n.set_measurements(5, 6);
    assert_eq!(n.secondary_mhz(), 42);
}

#[test]
fn omega_to_mhz_basic() {
    assert_eq!(omega_to_mhz(2.0 * PI * 0.1), 100);
    assert_eq!(omega_to_mhz(2.0 * PI * -0.25), -250);
    assert_eq!(omega_to_mhz(0.0), 0);
}

#[test]
fn omega_to_mhz_rounds_to_nearest() {
    assert_eq!(omega_to_mhz(2.0 * PI * 0.0004), 0);
    assert_eq!(omega_to_mhz(2.0 * PI * 0.0006), 1);
    assert_eq!(omega_to_mhz(2.0 * PI * -0.0006), -1);
}

#[test]
fn omega_to_mhz_saturates() {
    assert_eq!(omega_to_mhz(2.0 * PI * 100.0), i16::MAX);
    assert_eq!(omega_to_mhz(2.0 * PI * -100.0), i16::MIN);
    assert_eq!(omega_to_mhz(f64::INFINITY), i16::MAX);
    assert_eq!(omega_to_mhz(f64::NAN), 0);
}

#[test]
fn quantisation_error_is_at_most_half_a_millihertz() {
    let bound = 0.0005 * 2.0 * PI + 1e-12;
    for k in -1000..1000 {
        let w = f64::from(k) * 0.0137;
        assert!((mhz_to_omega(omega_to_mhz(w)) - w).abs() <= bound);
    }
}

#[test]
fn power_scaling() {
    assert_eq!(pu_to_milli(0.5), 500);
    assert_eq!(pu_to_milli(-0.1234), -123);
    assert_eq!(pu_to_milli(100.0), i16::MAX);
    assert_eq!(pu_to_milli(-100.0), i16::MIN);
    assert_eq!(pu_to_milli(f64::NAN), 0);
    assert_eq!(milli_to_pu(500), 0.5);
}
