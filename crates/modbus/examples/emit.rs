use modbus::{Adu, Pdu, Request, Response, encode};

fn emit(label: &str, tid: u16, pdu: Pdu) {
    let frame = encode(&Adu { tid, unit: 1, pdu }).expect("encode");
    let hex: String = frame.iter().map(|b| format!("{:02x}", b)).collect();
    println!("{} {}", label, hex);
}

fn main() {
    emit(
        "req",
        1,
        Pdu::Request(Request::ReadHoldingRegisters { addr: 0, qty: 10 }),
    );
    emit(
        "resp",
        1,
        Pdu::Response(Response::ReadHoldingRegisters {
            values: vec![1, 500],
        }),
    );
    emit(
        "req",
        2,
        Pdu::Request(Request::WriteSingleRegister {
            addr: 1,
            value: 500,
        }),
    );
    emit(
        "resp",
        2,
        Pdu::Response(Response::WriteSingleRegister {
            addr: 1,
            value: 500,
        }),
    );
    emit(
        "req",
        3,
        Pdu::Request(Request::WriteMultipleRegisters {
            addr: 0x10,
            values: vec![1, 500],
        }),
    );
    emit(
        "resp",
        3,
        Pdu::Response(Response::WriteMultipleRegisters { addr: 0x10, qty: 2 }),
    );
    emit(
        "resp",
        4,
        Pdu::Response(Response::Exception {
            function: 3,
            code: 2,
        }),
    );
    emit(
        "req",
        5,
        Pdu::Request(Request::ReadHoldingRegisters {
            addr: 100,
            qty: 125,
        }),
    );
    emit(
        "resp",
        5,
        Pdu::Response(Response::ReadHoldingRegisters {
            values: (0..125u16).collect(),
        }),
    );
    emit(
        "req",
        6,
        Pdu::Request(Request::WriteMultipleRegisters {
            addr: 200,
            values: (0..123u16).collect(),
        }),
    );
}
