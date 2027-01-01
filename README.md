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

## Safety & liability — read before plugging anything into a vehicle

This is hobbyist software, provided **AS IS, with no warranty of any kind**
(see `LICENSE`). By using it you accept full responsibility for what happens
to your vehicle, your modules, and anything attached to them.

- Vehicles are safety-critical machines. Software that talks to them — and
  especially software that **writes to engine controllers** — can brick a
  module, disable a vehicle, or worse if used carelessly or on hardware it
  was never tested against.
- This software has been developed against specific hardware (a 1996 GMC
  Yukon and a bench simulator). **Your vehicle may behave differently.**
- Write operations are gated behind multiple safety checks (saved full read,
  checksum validation, battery voltage check, explicit typed confirmation).
  Those checks exist because mistakes are real: don't bypass them, bench-test
  on a spare module before ever writing to a vehicle, and never flash
  anything you can't afford to replace.
- Modifying emissions-related calibrations may be illegal where you live
  (in the US, EPA anti-tampering rules apply to on-road vehicles). You are
  responsible for knowing and following your local laws.
- Never configure or operate this software while driving.
- Not affiliated with, endorsed by, or supported by General Motors, ELM
  Electronics, or any vehicle or tool manufacturer. All trademarks belong
  to their respective owners.

The authors and contributors accept no liability for damage, loss, or legal
consequences arising from use of this software. If that's not acceptable to
you, don't use it.

## License

MIT — see `LICENSE`.
