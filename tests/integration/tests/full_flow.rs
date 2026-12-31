//! End-to-end: the real client stack over TCP against the real simulator —
//! init, PIDs, VIN, DTCs, clear, traffic-log round trip.

use obd_core::j1979;
use obd_core::log::TrafficReader;
use obd_core::params::Params;
use obd_core::session::Session;
use obd_core::{open_tcp, ElmError, ElmOptions};
use obd_sim::{serve_tcp, Scenario};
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

fn bench_scenario() -> Scenario {
    let mut pids = BTreeMap::new();
    pids.insert("04".to_string(), "0.2".to_string());
    pids.insert("0C".to_string(), "800".to_string());
    pids.insert("0D".to_string(), "42".to_string());
    pids.insert("42".to_string(), "12.5".to_string());
    Scenario {
        name: "test-bench".into(),
        pids,
        stored_dtc: vec!["P0133".into(), "P0141".into()],
        pending_dtc: vec!["P0300".into()],
        ..Default::default()
    }
}

fn params() -> Params {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../params");
    Params::load_dir(&dir).expect("params dir must load")
}

#[test]
fn full_bench_flow() {
    let addr = start_sim(bench_scenario());
    let transport = open_tcp(&addr, Duration::from_millis(400)).unwrap();

    let tmp = tempfile::NamedTempFile::new().unwrap();
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(tmp.path())
        .unwrap();

    let mut session = Session::open(
        transport,
        ElmOptions::default(),
        params(),
        Some(Box::new(log_file)),
    )
    .unwrap();

    // Init report
    assert_eq!(session.adapter.as_deref(), Some("ELM327 v1.5"));
    assert_eq!(session.protocol_desc.as_deref(), Some("SAE J1850 VPW"));
    assert!(session.battery_volts.unwrap() > 11.0);

    // VIN (mode 09 02)
    assert_eq!(session.vin().unwrap(), "SIMULATEDVEHICLE1");

    // DTCs (mode 03 / 07)
    assert_eq!(
        session.dtc(j1979::MODE_STORED_DTC).unwrap(),
        vec!["P0133", "P0141"]
    );
    assert_eq!(session.dtc(j1979::MODE_PENDING_DTC).unwrap(), vec!["P0300"]);

    // MIL status (mode 01 01)
    let (mil, count) = session.mil_status().unwrap();
    assert!(!mil);
    assert_eq!(count, 2);

    // RPM (mode 01 0C)
    let rpm_def = session.params.get(0x01, 0x0C).unwrap().clone();
    let rpm = session.request_param(&rpm_def).unwrap();
    assert_eq!(rpm.name, "Engine RPM");
    assert!((rpm.value - 800.0).abs() < 1.0, "rpm = {}", rpm.value);
    assert_eq!(rpm.raw, vec![0x0C, 0x80]); // 800 * 4 = 3200 = 0x0C80

    // Supported bitmap includes RPM
    let resp = session.request("0100").unwrap();
    let flat: Vec<u8> = resp.data_lines.concat();
    assert_eq!(&flat[..2], &[0x41, 0x00]);
    let supported = j1979::supported_from_bitmap(flat[2], flat[3], flat[4], flat[5], 1);
    assert!(supported.contains(&0x0C), "supported: {supported:?}");

    // Module voltage PID matches scenario
    let v_def = session.params.get(0x01, 0x42).unwrap().clone();
    let v = session.request_param(&v_def).unwrap();
    assert!((v.value - 12.5).abs() < 0.02, "v = {}", v.value);

    // Clear (sim path only; CLI gates the real thing behind confirmation)
    session.clear_dtc().unwrap();
    // Empty DTC list -> the adapter answers NO DATA -> typed error, not silence.
    assert!(matches!(
        session.dtc(j1979::MODE_STORED_DTC),
        Err(obd_core::session::SessionError::Elm(ElmError::NoData))
    ));

    // Traffic log captured everything from ATZ onward
    let f = std::fs::File::open(tmp.path()).unwrap();
    let mut r = TrafficReader::new(f);
    let first = r.next_record().unwrap().unwrap();
    assert_eq!((first.dir.as_str(), first.text.as_str()), ("tx", "ATZ"));
    let mut count = 1;
    let mut rx_lines = 0;
    while let Some(rec) = r.next_record().unwrap() {
        if rec.dir == "rx" {
            rx_lines += 1;
        }
        count += 1;
    }
    assert!(
        count > 25,
        "expected a full transcript, got {count} records"
    );
    assert!(rx_lines > 8, "expected rx lines, got {rx_lines}");
}
