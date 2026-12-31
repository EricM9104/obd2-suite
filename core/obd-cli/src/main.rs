//! obd-cli — raw terminal, traffic log, DTCs, standard PIDs (Phase 1).
//!
//! Device selection: --tcp host:port (WiFi adapter / obd-sim), --port PATH
//! (USB serial, or a BT-SPP COM port after OS binding), --pty PATH (Unix,
//! obd-sim --pty). Everything the CLI exchanges can be logged with --log.

use clap::Parser;
use obd_core::j1979;
use obd_core::log::{TrafficReader, TrafficRecord};
use obd_core::params::{ParamDef, Params};
use obd_core::session::{Session, SessionError};
use obd_core::transport::{open_serial, open_tcp, SerialOpen, Transport};
use obd_core::{ElmError, ElmOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "obd-cli",
    version,
    about = "OBD2 bench CLI — ELM327 / J1850 VPW (Phase 1)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,

    /// Serial port path (USB ELM327, or BT-SPP port after OS binding)
    #[arg(long, value_name = "PATH")]
    port: Option<String>,

    /// Serial baud rate (ELM327 default per datasheet)
    #[arg(long, default_value_t = 38400, value_name = "BAUD")]
    baud: u32,

    /// TCP device, host:port (WiFi adapter or obd-sim)
    #[arg(long, value_name = "HOST:PORT")]
    tcp: Option<String>,

    /// PTY slave path (obd-sim --pty) — Unix only
    #[arg(long, value_name = "PATH")]
    #[cfg_attr(windows, arg(hide = true))]
    pty: Option<String>,

    /// Directory of user-editable parameter definitions
    #[arg(long, default_value = "params", value_name = "DIR")]
    params_dir: PathBuf,

    /// Traffic log output (JSONL, appended)
    #[arg(long, value_name = "FILE")]
    log: Option<PathBuf>,

    /// Per-command timeout in milliseconds
    #[arg(long, default_value_t = 5000, value_name = "MS")]
    timeout_ms: u64,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// Connect, initialize, show adapter info
    Probe,
    /// Interactive raw terminal; every byte is logged with --log
    Terminal,
    /// Read the VIN (mode 09 02)
    Vin,
    /// Read DTCs (stored 03 / pending 07 / permanent 0A / MIL status)
    Dtc {
        #[arg(long)]
        pending: bool,
        #[arg(long)]
        permanent: bool,
        #[arg(long)]
        mil: bool,
    },
    /// Clear stored DTCs (mode 04) — requires a typed confirmation
    Clear,
    /// List parameter definitions with their sources
    Pids,
    /// Read one parameter by id (e.g. m01_0c_rpm) or hex request (e.g. 010C)
    Pid { id: String },
    /// Poll parameters continuously
    Monitor {
        /// Pause between full cycles (ms)
        #[arg(long, default_value_t = 1000)]
        interval_ms: u64,
        /// Stop after this many seconds
        #[arg(long)]
        duration_secs: Option<u64>,
        /// Parameter ids or hex requests (default: all mode-01 values)
        ids: Vec<String>,
    },
    /// Pretty-print (and best-effort decode) a traffic log
    Replay { path: PathBuf },
}

fn main() {
    // Behave like a normal Unix tool in pipes (`obd-cli replay ... | head`):
    // die silently on SIGPIPE instead of panicking on EPIPE.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let cli = Cli::parse();
    if let Err(e) = run(&cli) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(cli: &Cli) -> Result<(), String> {
    match &cli.cmd {
        Cmd::Replay { path } => replay(cli, path),
        Cmd::Pids => {
            let params = load_params(cli)?;
            let header = format!(
                "{:<24} {:<8} {:<8} {:<10} {:<12} {}",
                "id", "mode", "pid", "unit", "status", "source"
            );
            println!("{header}");
            for d in params.defs() {
                println!(
                    "{:<24} 0x{:02X}   0x{:04X}  {:<10} {:<12} {}",
                    d.id,
                    d.mode,
                    d.pid,
                    if d.unit.is_empty() { "-" } else { &d.unit },
                    d.verified.to_string(),
                    d.source
                );
            }
            Ok(())
        }
        Cmd::Probe => {
            let params = load_params(cli)?;
            let s = open_session(cli, params)?;
            println!("transport: {}", s.transport_desc);
            println!("adapter:   {:?}", s.adapter);
            println!("protocol:  {:?}", s.protocol_desc);
            if let Some(v) = s.battery_volts {
                println!("battery:   {v:.1} V (ATRV)");
            }
            println!("init transcript:");
            for line in &s.init_transcript {
                println!("  {line}");
            }
            Ok(())
        }
        Cmd::Vin => {
            let params = load_params(cli)?;
            let mut s = open_session(cli, params)?;
            let vin = s.vin().map_err(|e| e.to_string())?;
            println!("VIN: {vin}");
            Ok(())
        }
        Cmd::Dtc {
            pending,
            permanent,
            mil,
        } => {
            let params = load_params(cli)?;
            let mut s = open_session(cli, params)?;
            if *mil {
                let (on, count) = s.mil_status().map_err(|e| e.to_string())?;
                println!(
                    "MIL (check-engine light): {}, DTC count: {count}  [SAE J1979 Mode 01 PID 01]",
                    if on { "ON" } else { "off" }
                );
            }
            if !*pending && !*permanent {
                let codes = s.dtc(j1979::MODE_STORED_DTC).map_err(|e| e.to_string())?;
                report("stored", codes);
            }
            if *pending {
                let codes = s.dtc(j1979::MODE_PENDING_DTC).map_err(|e| e.to_string())?;
                report("pending", codes);
            }
            if *permanent {
                let codes = s
                    .dtc(j1979::MODE_PERMANENT_DTC)
                    .map_err(|e| e.to_string())?;
                report("permanent", codes);
            }
            Ok(())
        }
        Cmd::Clear => {
            let params = load_params(cli)?;
            let mut s = open_session(cli, params)?;
            let volts = s.battery().map_err(|e| e.to_string())?;
            println!("battery (ATRV): {volts:.1} V");
            println!("WARNING: mode 04 clears stored DTCs and resets readiness monitors.");
            print!("type CONFIRM CLEAR DTC to proceed: ");
            std::io::stdout().flush().ok();
            let mut line = String::new();
            std::io::stdin()
                .read_line(&mut line)
                .map_err(|e| e.to_string())?;
            if line.trim() != "CONFIRM CLEAR DTC" {
                println!("aborted (confirmation phrase did not match)");
                return Ok(());
            }
            s.clear_dtc().map_err(|e| e.to_string())?;
            s.log_note("mode 04 executed after typed confirmation");
            println!("cleared.");
            Ok(())
        }
        Cmd::Pid { id } => {
            let params = load_params(cli)?;
            let def = resolve_def(&params, id)?.clone();
            let mut s = open_session(cli, params)?;
            if def.mode == 0x01 && [0x00, 0x20, 0x40].contains(&def.pid) {
                print_supported(&mut s, &def)?;
            } else {
                let v = s.request_param(&def).map_err(|e| e.to_string())?;
                println!("{}: {:.2} {} (raw {:02X?})", v.name, v.value, v.unit, v.raw);
            }
            println!("[{}] source: {}", def.verified, def.source);
            Ok(())
        }
        Cmd::Monitor {
            interval_ms,
            duration_secs,
            ids,
        } => {
            let params = load_params(cli)?;
            let defs: Vec<ParamDef> = if ids.is_empty() {
                params
                    .defs_for_mode(0x01)
                    .into_iter()
                    .filter(|d| ![0x00, 0x20, 0x40].contains(&d.pid))
                    .cloned()
                    .collect()
            } else {
                ids.iter()
                    .map(|id| resolve_def(&params, id).cloned())
                    .collect::<Result<Vec<_>, _>>()?
            };
            let mut s = open_session(cli, params)?;
            let start = std::time::Instant::now();
            let limit = (*duration_secs).map(Duration::from_secs);
            println!("monitoring {} parameters (ctrl-c to stop)", defs.len());
            loop {
                if let Some(l) = limit {
                    if start.elapsed() >= l {
                        break;
                    }
                }
                for def in &defs {
                    let t = start.elapsed().as_secs_f64();
                    match s.request_param(def) {
                        Ok(v) => println!("[+{t:8.2}s] {:<28} {:>9.2} {}", v.name, v.value, v.unit),
                        Err(SessionError::Elm(ElmError::NoData)) => {
                            println!("[+{t:8.2}s] {:<28}      no data", def.name)
                        }
                        Err(e) => println!("[+{t:8.2}s] {:<28}      error: {e}", def.name),
                    }
                }
                std::thread::sleep(Duration::from_millis(*interval_ms));
            }
            Ok(())
        }
        Cmd::Terminal => {
            let params = load_params(cli)?;
            let mut s = open_session(cli, params)?;
            println!("raw terminal — lines go straight to the adapter.");
            println!(
                "/help local commands, /quit exits. Logging: {}",
                s.logging()
            );
            let stdin = std::io::stdin();
            loop {
                print!("obd> ");
                std::io::stdout().flush().ok();
                let mut line = String::new();
                if stdin.read_line(&mut line).unwrap_or(0) == 0 {
                    break; // EOF
                }
                let t = line.trim();
                match t {
                    "" => continue,
                    "/quit" | "/q" => break,
                    "/help" => {
                        println!("local: /help /quit  — anything else is sent to the adapter");
                    }
                    _ => match s.command(t) {
                        Ok(r) => {
                            for l in &r.lines {
                                println!("{l}");
                            }
                        }
                        Err(e) => println!("!! {e}"),
                    },
                }
            }
            println!("bye");
            Ok(())
        }
    }
}

fn report(kind: &str, codes: Vec<String>) {
    let text = if codes.is_empty() {
        "none".to_string()
    } else {
        codes.join(", ")
    };
    println!("{kind} DTCs: {text}");
}

fn load_params(cli: &Cli) -> Result<Params, String> {
    Params::load_dir(&cli.params_dir).map_err(|e| format!("parameter definitions: {e}"))
}

fn open_session(cli: &Cli, params: Params) -> Result<Session, String> {
    let transport = open_device(cli)?;
    let opts = ElmOptions {
        total_timeout: Duration::from_millis(cli.timeout_ms),
        ..Default::default()
    };
    let log = match &cli.log {
        Some(path) => {
            let f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| format!("log {}: {e}", path.display()))?;
            Some(Box::new(f) as Box<dyn std::io::Write + Send>)
        }
        None => None,
    };
    let mut s = Session::open(transport, opts, params, log).map_err(|e| e.to_string())?;
    s.log_note(&format!(
        "session opened: transport={}, adapter={:?}, protocol={:?}, battery={:?}",
        s.transport_desc, s.adapter, s.protocol_desc, s.battery_volts
    ));
    Ok(s)
}

fn open_device(cli: &Cli) -> Result<Box<dyn Transport>, String> {
    if let Some(addr) = &cli.tcp {
        return open_tcp(addr, Duration::from_millis(cli.timeout_ms)).map_err(|e| e.to_string());
    }
    #[cfg(unix)]
    if let Some(path) = &cli.pty {
        return obd_core::transport::open_pty(path, Duration::from_millis(cli.timeout_ms))
            .map_err(|e| e.to_string());
    }
    if let Some(path) = &cli.port {
        return open_serial(SerialOpen {
            path: path.clone(),
            baud: cli.baud,
            timeout: Duration::from_millis(cli.timeout_ms),
        })
        .map_err(|e| e.to_string());
    }
    Err(
        "no device selected — pass --port /dev/ttyUSB0, --tcp host:port, or --pty /path (unix)"
            .into(),
    )
}

fn resolve_def<'a>(params: &'a Params, id: &str) -> Result<&'a ParamDef, String> {
    // "010C"-style hex request -> mode 01 PID lookup
    if id.len() == 4 && id.chars().all(|c| c.is_ascii_hexdigit()) {
        if let Some(def) = params.get(0x01, u16::from_str_radix(id, 16).unwrap()) {
            return Ok(def);
        }
    }
    params
        .get_by_id(id)
        .ok_or_else(|| format!("unknown parameter '{id}' — run `pids` to list definitions"))
}

fn print_supported(s: &mut Session, def: &ParamDef) -> Result<(), String> {
    let resp = s
        .request(&format!("01{:02X}", def.pid))
        .map_err(|e| e.to_string())?;
    let flat: Vec<u8> = resp.data_lines.concat();
    if flat.len() < 6 || flat[0] != 0x41 || flat[1] as u16 != def.pid {
        return Err(format!("unexpected bitmap response: {flat:02X?}"));
    }
    let base = match def.pid {
        0x00 => 1,
        0x20 => 33,
        _ => 65,
    };
    let pids = j1979::supported_from_bitmap(flat[2], flat[3], flat[4], flat[5], base);
    println!("{}: {} of {} supported", def.name, pids.len(), 32);
    for p in &pids {
        let known = s
            .params
            .get(0x01, *p)
            .map(|d| d.name.as_str())
            .unwrap_or("(not in definitions)");
        println!("  0x{p:02X} {known}");
    }
    Ok(())
}

fn replay(cli: &Cli, path: &PathBuf) -> Result<(), String> {
    let params = load_params(cli)?;
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut r = TrafficReader::new(f);
    while let Some(rec) = r.next_record().map_err(|e| e.to_string())? {
        print_record(&rec, &params);
    }
    Ok(())
}

fn print_record(rec: &TrafficRecord, params: &Params) {
    let time = chrono::DateTime::from_timestamp_millis((rec.ts_us / 1000) as i64)
        .map(|d| d.format("%H:%M:%S%.3f").to_string())
        .unwrap_or_else(|| "--:--:--.---".into());
    println!("{time} {:>4} {}", rec.dir.to_uppercase(), rec.text);
    if rec.dir != "rx" {
        return;
    }
    // Best-effort decode of header-prefixed VPW data lines.
    let Ok(bytes) = parse_hex_line(&rec.text) else {
        return;
    };
    if bytes.len() < 4 || bytes[0] != 0x48 || bytes[1] != 0x6B {
        return;
    }
    let payload = &bytes[3..];
    if payload.len() >= 2 && payload[0] == 0x41 {
        let pid = payload[1] as u16;
        if let Some(def) = params.get(0x01, pid) {
            if let Ok(v) = params.decode(def, &payload[2..]) {
                println!("        => {}: {v:.2} {}", def.name, def.unit);
            }
        }
    } else if matches!(payload.first(), Some(0x43 | 0x47 | 0x4A)) {
        let codes = j1979::decode_dtc_list(payload);
        if !codes.is_empty() {
            println!("        => DTCs: {}", codes.join(", "));
        }
    } else if payload.first() == Some(&0x44) {
        println!("        => DTCs cleared");
    }
}

fn parse_hex_line(line: &str) -> Result<Vec<u8>, ()> {
    let toks: Vec<&str> = line.split_whitespace().collect();
    if toks.is_empty() {
        return Err(());
    }
    let mut out = Vec::with_capacity(toks.len());
    for t in toks {
        if t.len() != 2 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(());
        }
        out.push(u8::from_str_radix(t, 16).map_err(|_| ())?);
    }
    Ok(out)
}
