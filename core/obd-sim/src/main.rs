use clap::Parser;
use obd_sim::scenario::Scenario;
use obd_sim::server::{serve_pty, serve_tcp};
use std::net::TcpListener;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "obd-sim",
    version,
    about = "ELM327 + J1850 VPW vehicle simulator (TCP / PTY)"
)]
struct Args {
    /// Scenario YAML (default: scenarios/yukon-bench.yaml)
    #[arg(long, value_name = "FILE")]
    scenario: Option<PathBuf>,

    /// Serve on TCP host:port (default 127.0.0.1:35000)
    #[arg(long, value_name = "ADDR")]
    tcp: Option<String>,

    /// Serve on a Unix PTY (prints the slave path)
    #[arg(long)]
    pty: bool,
}

fn main() {
    let args = Args::parse();
    let path = args
        .scenario
        .clone()
        .unwrap_or_else(|| PathBuf::from("scenarios/yukon-bench.yaml"));
    let scenario = match Scenario::load(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(2);
        }
    };
    println!(
        "scenario '{}': {} pids, {} stored DTCs, faults {:?}",
        scenario.name,
        scenario.pids.len(),
        scenario.stored_dtc.len(),
        scenario.faults
    );

    if args.pty {
        #[cfg(unix)]
        {
            match serve_pty(scenario.clone()) {
                Ok(p) => {
                    println!("PTY: {}", p.display());
                    loop {
                        std::thread::park();
                    }
                }
                Err(e) => {
                    eprintln!("error: pty: {e}");
                    std::process::exit(2);
                }
            }
        }
        #[cfg(not(unix))]
        {
            eprintln!("error: --pty is not supported on this platform; use --tcp");
            std::process::exit(2);
        }
    }

    let addr = args.tcp.unwrap_or_else(|| "127.0.0.1:35000".to_string());
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("error: cannot bind {addr}: {e}");
            std::process::exit(2);
        }
    };
    println!("listening on tcp://{addr} (ctrl-c to stop)");
    serve_tcp(listener, scenario);
}
