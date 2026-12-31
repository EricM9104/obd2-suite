# obd2-suite

Homebrew, open-source (MIT) OBD2 logging and tuning suite. No licensing or
feature locks.

- Vehicle target: 1996 GMC Yukon — SAE J1850 VPW (DLC pin 2, 10.4 kbaud).
- Later target: LS1B / "0411" PCM swap read-tune-write (Phase 3, bench first).
- Platforms: Linux, Windows, macOS (aarch64), Android.

## Safety rules (enforced in code, not just docs)

1. **No invented data.** Every PID/address/checksum/key definition carries a
   `source` citation or it is refused by the loader. Community-sourced entries
   are marked `verified = false` until confirmed against the real vehicle.
2. **Writing is gated.** A write requires: saved full read (sha256 pinned) →
   fresh re-read diff == 0 → checksum validation (algorithm must itself be
   cited) → battery voltage ≥ threshold → typed confirmation → write →
   read-back verify. Every step is logged.
3. **Simulator and tests first.** `obd-sim` emulates an ELM327 + VPW vehicle;
   the client stack is validated against it before any vehicle is touched.

See `docs/PLAN.md` for the full plan, phase gates, and the verification ledger.

## Status

**Phase 0/1 in progress** — Rust core (`obd-core`), bench CLI (`obd-cli`),
ELM327/VPW simulator (`obd-sim`), J1979 standard PIDs, DTCs, traffic logging.
Flutter app + FFI: next (needs Flutter SDK).

## Quick start (bench, no vehicle)

```sh
cargo run -p obd-sim -- --scenario scenarios/yukon-bench.yaml --tcp 127.0.0.1:35000
cargo run -p obd-cli -- --tcp 127.0.0.1:35000 probe
cargo run -p obd-cli -- --tcp 127.0.0.1:35000 dtc
cargo run -p obd-cli -- --tcp 127.0.0.1:35000 monitor --duration-secs 10
```

With a real USB ELM327 adapter (default 38400 baud):

```sh
cargo run -p obd-cli -- --port /dev/ttyUSB0 probe
```

## License

MIT — see `LICENSE`.
