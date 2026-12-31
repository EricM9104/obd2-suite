//! Fault injection: the client must fail loudly and typed — never silently
//! mis-decode.

use obd_core::elm327::ElmError;
use obd_core::params::Params;
use obd_core::session::{Session, SessionError};
use obd_core::{open_tcp, ElmOptions};
use obd_sim::{serve_tcp, Faults, Scenario};
use std::collections::BTreeMap;
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

fn start_sim(sc: Scenario) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    thread::spawn(move || serve_tcp(listener, sc));
    addr
}

fn scenario_with_faults(faults: Faults) -> Scenario {
    let mut pids = BTreeMap::new();
    pids.insert("0C".to_string(), "800".to_string());
    Scenario {
        name: "test-faults".into(),
        pids,
        stored_dtc: vec!["P0133".into()],
        faults,
        ..Default::default()
    }
}

fn params() -> Params {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../params");
    Params::load_dir(&dir).unwrap()
}

fn open(sc: Scenario) -> Session {
    let addr = start_sim(sc);
    let transport = open_tcp(&addr, Duration::from_millis(300)).unwrap();
    Session::open(transport, ElmOptions::default(), params(), None).unwrap()
}

fn rpm_def(s: &Session) -> obd_core::ParamDef {
    s.params.get(0x01, 0x0C).unwrap().clone()
}

#[test]
fn no_data_pid_is_typed_error() {
    let mut s = open(scenario_with_faults(Faults {
        no_data_pids: vec!["0C".into()],
        ..Default::default()
    }));
    let def = rpm_def(&s);
    match s.request_param(&def) {
        Err(SessionError::Elm(ElmError::NoData)) => {}
        other => panic!("expected NoData, got {other:?}"),
    }
}

#[test]
fn unable_to_connect_is_typed_error() {
    let mut s = open(scenario_with_faults(Faults {
        unable_to_connect: true,
        ..Default::default()
    }));
    let def = rpm_def(&s);
    // First data request after fixed-protocol init: BUS INIT...FAILED
    match s.request_param(&def) {
        Err(SessionError::Elm(ElmError::BusInitFailed)) => {}
        other => panic!("expected BusInitFailed, got {other:?}"),
    }
    // Later requests: UNABLE TO CONNECT
    match s.request_param(&def) {
        Err(SessionError::Elm(ElmError::UnableToConnect)) => {}
        other => panic!("expected UnableToConnect, got {other:?}"),
    }
}

#[test]
fn hangup_is_reported_not_silent() {
    let mut s = open(scenario_with_faults(Faults {
        hangup_after_requests: 2,
        ..Default::default()
    }));
    let def = rpm_def(&s);
    // Two requests are answered normally...
    assert!((s.request_param(&def).unwrap().value - 800.0).abs() < 1.0);
    assert!((s.request_param(&def).unwrap().value - 800.0).abs() < 1.0);
    // ...then the adapter vanishes; the client must surface an error.
    let r = s.request_param(&def);
    assert!(r.is_err(), "expected an error after hangup, got {r:?}");
}

#[test]
fn garbled_line_is_typed_error() {
    let mut s = open(scenario_with_faults(Faults {
        garble_every: 1,
        ..Default::default()
    }));
    let def = rpm_def(&s);
    match s.request_param(&def) {
        Err(SessionError::Elm(ElmError::Garbled(_))) => {}
        other => panic!("expected Garbled, got {other:?}"),
    }
}

#[test]
fn garbage_request_gets_rejected_by_adapter() {
    let mut s = open(scenario_with_faults(Faults::default()));
    match s.command("ZZZZ??") {
        Ok(r) => {
            assert!(
                r.lines.iter().any(|l| l.trim() == "?"),
                "lines: {:?}",
                r.lines
            );
        }
        Err(e) => panic!("expected '?' reply, got {e}"),
    }
}
