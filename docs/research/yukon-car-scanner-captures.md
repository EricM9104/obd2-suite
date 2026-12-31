# Yukon captures — Car Scanner (phone) + Bluetooth ELM327

**Provenance:** the project owner's own 1996 GMC Yukon, logged Oct 2025 – Oct 2026
(47 sessions, ~80 MB) with the "Car Scanner" phone app over a Bluetooth ELM327,
kept in `yukon scanner old data for reference/` in the working tree.

**GPS is an intentional part of these logs** (owner-enabled data-logging
setting): 7 sessions carry real coordinates, ~6,500 points total. That makes
location an auxiliary channel our own logger must support — see §5 — and also
the reason this folder is **not in git**: a public repository must not publish
a year of driving history (home, work, routes). The owner can override this
locally; the default protects the public repo.

## 1. What was actually on the bus (capture-verified for this vehicle)

Car Scanner's default poll set for this vehicle — all SAE J1979 Mode 01, all
seen working on the Yukon (source: owner's captures, this directory; formulas
per SAE J1979 / ISO 15031-5, already cited in `params/j1979.toml`):

| Capture column | Mode/PID | in j1979.toml |
|---|---|---|
| Calculated engine load value (%) | 01 04 | ✓ m01_04_engine_load |
| Engine coolant temperature (℉) | 01 05 | ✓ (file is °F; we store °C) |
| Short/Long term fuel trim Bank 1 & 2 (%) | 01 06–09 | ✓ |
| Intake manifold absolute pressure (kPa) | 01 0B | ✓ |
| Engine RPM (rpm) | 01 0C | ✓ |
| Vehicle speed (mph) | 01 0D | ✓ |
| Timing advance (°) | 01 0E | ✓ |
| Intake air temperature (℉) | 01 0F | ✓ |
| MAF air flow rate (g/sec) | 01 10 | ✓ |
| Throttle position (%) | 01 11 | ✓ |
| Distance travelled with MIL on (miles) | 01 21 | ✓ |
| Warm-ups since codes cleared | 01 30 | ✓ |
| Distance since codes cleared (miles) | 01 31 | ✓ |
| Barometric pressure (kPa) | 01 33 | ✓ |
| Control module voltage (V) | 01 42 | ✓ (values 13–14 V running) |
| Absolute load value (%) | 01 43 | ✓ |
| Fuel/Air commanded equivalence ratio | 01 44 | ✓ |
| Relative throttle position (%) | 01 45 | ✓ |
| Ambient air temperature (℉) | 01 46 | ✓ |
| Absolute throttle position B (%) | 01 47 | ✓ |
| Commanded throttle actuator (%) | 01 4C | ✓ |

**Present in captures but not yet in j1979.toml** (standard, cited; add when
the monitor needs them): 01 14/15/18/19 (O2 B1S1/B1S2/B2S1/B2S2 voltage+STFT),
01 2E (commanded evap purge), 01 2F (fuel level), 01 32 (evap vapor pressure),
01 3C/3E (catalyst temp B1S1/B2S1), 01 4A/4B (accelerator pedal D/E).

**Sanity anchor:** "OBD Module Voltage" ≈ 13.2–14.2 V while running — consistent
with the 0x42 formula `(A*256+B)/1000`; matches the vehicle's charging voltage.

## 2. NOT bus data (app-computed — never treat as PIDs)

Average fuel consumption / fuel used / fuel price / trip distances (app trip
meters), Average speed, Fuel economizer, Instant engine power & Power from MAF
(app-computed hp), Calculated boost (= MAP − barometric), Vehicle acceleration
(derived), Engine RPM x1000 (derived), Latitude / Longitude (phone GPS).

## 3. GM Mode 22 — ledger item S2 status

**No GM-enhanced (Mode 22) columns appear in any capture** — checked across all
47 sessions (incl. the 2026 files): every column is standard Mode 01, app-computed,
or phone GPS. Car Scanner ran only the standard set on this vehicle. So
community-documented Mode 22 PIDs (PLAN §10 S1/S2) remain *unverified for this
vehicle*; Phase 2 confirms them from our own captures, cross-checked against the
GM service manual data-stream list. (Car Scanner's custom-PID feature can serve
as an independent cross-check later.)

## 4. Throughput — the real number for the Phase 2 poll scheduler

One 49-minute drive (`2026-01-11`): 32,029 rows at ~55 ms/row — but Car Scanner
repeats last-known values each row; actual value changes:

| Parameter | changes/sec over the session |
|---|---|
| Engine RPM | 0.35 |
| Vehicle speed | 0.08 |
| Coolant temp | 0.02 |
| Module voltage | ~0.00 |

i.e. **per-parameter freshness on this bus is well under 1 Hz** when many PIDs
are in the rotation — 10.4 kbaud can only carry a handful of request/reply
exchanges per second. Design consequence (already in PLAN §9 P2): the poll
scheduler must treat bus budget as the scarce resource, poll only what is
displayed, and display staleness honestly (timestamp every value).

## 5. Fixture value + design consequence: auxiliary channels

These CSVs are *value-level* (decoded, no raw wire bytes), so they cannot drive
the ELM simulator — but they are the yardstick for the Phase 2 CSV/replay layer:
same columns must reproduce plausible curves, and any PID we claim is
"capture-verified" must trace back here. Phase 2's CSV importer will read this
format (time + `Name (unit)` wide layout) as an import source.

Because the owner logs GPS deliberately, our Phase 2 CSV format gets proper
**auxiliary channels** (gps.latitude, gps.longitude, gps.altitude, gps.speed,
accel etc.) alongside bus parameters — injected from the phone on Android
through the same platform-injection seam as Bluetooth, so the core stays
platform-neutral. And because aux channels can carry location, the logger
grows a **"share without location" redaction export** from day one: strip
aux/location columns for anything that leaves the machine.
