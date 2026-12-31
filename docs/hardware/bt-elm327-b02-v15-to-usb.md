# BT ELM327 (B02 V1.5 stack) → USB/serial conversion

Goal: bench/laptop use over USB instead of Bluetooth, keeping the adapter
reversible. Reference photos (local only): `picture reference/`.

## What the unit actually is

Photos show a **three-board telescoping stack**:

| Board | Contents | Role |
|---|---|---|
| Green board | Transistor pairs + resistor networks (the VPW transceiver), DLC protection diodes, 5 V LDO ("8015"), 6-pin headers | Vehicle side: DLC connector, bus levels |
| Black board ("CY-BT-05" sticker, M25:16) | **PIC18F25K80-I/SS** (the canonical "v1.5"-clone ELM chip), 4 MHz can, 1117-3.3 LDO (U4, adjacent to the BT header), 5 V LDO, two 6-pin male headers | The ELM327 itself — speaks TTL UART |
| Blue daughterboard (VD1022) | BT-SPP module, castellated pads | **BT↔UART bridge only** — radio in, UART out |

Key consequences:

- The ELM chip being a **PIC18F25K80** confirms v1.5-class firmware: full AT
  command set (ATSH/ATCRA header addressing, ATST timing) — what Phase 2's GM
  Mode 22 needs.
- The **1117-3.3 LDO sits next to the 6-pin header that powers the BT module**
  → the BT-side UART is **3.3 V logic** (the PIC runs at 5 V; stock designs
  feed the BT module 3.3 V).
- The blue board is pluggable. The conversion is: unplug it, put a USB-TTL
  bridge on those same pins (GND + TX + RX). Nothing else changes.

Our `obd-cli` already speaks this exact thing: `--port` = serial, default
38400 baud (ELM default per the ELM327 datasheet).

## Bench power supply

**Getting a dedicated unit** — spec it once, for everything: the ELM adapter
now, the Arduino rigs, the DIY VPW interface, and the 0411 flash bench later.

- **0–30 V / 10 A** complete unit is the sweet spot (~$50–70: Kaiweets /
  RIDEN / KORAD class). A full PCM flash draws ~1 A; above 10 A buys nothing
  on this bench.
- **Adjustable current limit (CC mode)** is the feature that matters:
  0.2 A while powering the ELM adapter (wiring mistakes become harmless
  current-limiting), 1–2 A for PCM flash. PCM Hammer's public docs recommend
  12.5–14 V at ~1 A with a good supply — weak power mid-write is the brick
  scenario the Phase 3 gate exists to prevent.
- **Fine adjustment (0.01 V steps) + preset memories**: you will live at
  12.0 V ("battery"), 13.0–13.8 V ("running/flash").
- **OVP set ~15.5 V** protects the PCM from a mis-set knob.
- Digital V/A readout, output on/off switch.

The adapter itself draws tens of milliamps — 11.5–14.5 V is the realistic
vehicle-battery window; the clone is not picky, and ATRV just reads whatever
pin 16 carries. Bonus: DMM-vs-ATRV agreement at a known setpoint validates
the adapter's battery-sense divider end-to-end — the same path the Phase 3
write-gate relies on.

## Parts to order (bench conversion)

| # | Item | Search terms / spec | ~USD | Source |
|---|---|---|---|---|
| 1 | OBD2 **female** pigtail | "OBD2 16 pin female connector pigtail / connector with wire leads" — labeled wires preferred | 8–12 | Amazon |
| 2 | USB-TTL bridge — **4× FT232RL Type-C breakout** (~$9/4) | "FT232RL USB to TTL serial converter 3.3V 5V breakout" — clone chips, fine on Linux (ftdi_sio); level jumper per board | 9 | Amazon |
| 3 | Dupont jumpers **F–F** | 10–20 cm, 40-pack — correct gender: both ends of the bridge (ELM header, FT232 pins) are male | 6 | Amazon |
| 4 | Bench PSU **0–30 V / 10 A** | CC current limit, OVP, presets, 0.01 V steps — sized for the 0411 flash bench (12.5–14 V @ ~1 A) | 50–70 | Amazon |
| 5 | *(optional)* OBD2 **male** connector w/ leads | for the Phase 3 DIY VPW interface + vehicle-side bench work | 9 | Amazon |

Core spend ≈ **$73** with the PSU. FT232RL 4-pack supersedes the CH340
suggestion: cheaper per unit, built-in Linux/macOS drivers, better
arbitrary-baud behavior for the Phase 3 interface. Clone-chip caveats: (a)
VCCIO jumper — set to 3.3 V for the ELM header if the board has one (either
position works electrically for this conversion: FT232 at 5 V VCCIO reads
3.3 V inputs fine); (b) on Windows, FTDI's official driver has a history of
disabling clone chips (PID→0000) — our bench is Linux, so this is only
relevant if the bridge travels to a Windows box; unbrick tools exist. (c)
RXD/TXD silkscreen orientation varies by vendor — if `probe` is silent,
swap TX/RX first (already in bring-up troubleshooting). If the FT232 boards
arrive with headers loose in the bag, solder the male headers in before use.

## Rule zero: identify before soldering


Pin numbering/order is not assumed from photos — measure it. Silkscreen is
partially resolved in photos; mis-wiring TX/RX on an unknown level is how
adapters die.

1. **Power from the bench** (see above), adapter assembled as stock first.
2. **Multimeter pass** on the 6-pin header the blue BT board sits on
   (relative to a known GND — regulator tab / DLC 4/5):
   - ~3.3 V steady → VCC (expected: the 1117-3.3 output)
   - 0 V → GND
   - idle-high (~3.3 V) → UART candidates (UART idles high)
   - floating/0 V, no data → module control pins (EN/KEY/STATE)
3. **Bitwise pass** (this is what the rig is for): probe the UART candidate
   pins at once, pair the phone, open a BT serial terminal app, send `ATI\r`:
   - The pin that bursts with `41 54 49` ("ATI") the moment you send =
     **data INTO the ELM** (BT-TX side) → **bridge TX connects here**.
   - The pin that bursts with `45 4C 4D ...` ("ELM327 v1.5") right after =
     **data OUT of the ELM** → **bridge RX connects here**.
   - Confirm 8N1 and the baud in Bitwise (expect 38400; some clones run
     9600 — whatever Bitwise decodes is the truth; record it here).

## The conversion

Any USB-TTL bridge (CH340 / CP2102 / FT232) with **common ground**:

```
USB bridge          ELM board header (where the blue board sits)
-----------         ----------------------------------------------
GND      ---------- GND
TXD      ---------- pin that carried "ATI"   (ELM's UART input)
RXD      ---------- pin that carried "ELM…"  (ELM's UART output)
(bridge VCC stays on its own USB 5 V — the board is powered from 12 V DLC)
```

Level notes:

- Expected UART side: **3.3 V** (the 1117-3.3 exists to power the BT module).
  Any bridge works; the chosen board is the 4× FT232RL Type-C breakout
  (listing photo verified): bottom 6-pin header `DTR RX TX VCC CTS GND`,
  pre-soldered, with a 5V/3.3V VCCIO jumper — **set to 3.3 V**, then confirm
  with the DMM that the UART pins idle ~3.3 V (the board also breaks out
  RXL/TXL pads; if the bottom RX/TX pair ever reads odd, measure the L-pads
  and use whichever pair idles at 3.3 V).
- `VCC`, `CTS`, `DTR` stay **unconnected** — the bridge self-powers from USB;
  the ELM board from 12 V. Only GND is shared.
- The bottom `RX`/`TX` labeling convention varies by vendor (chip-view vs
  remote-device-view). Bitwise identifies the ELM side; if the link is
  silent with the adapter LED blinking, swap RX/TX once and retry.
- Measure first anyway (Rule zero); record measured idle levels here.

## Bring-up sequence

```sh
# 1. Adapter alone (no vehicle): the ELM answers AT commands regardless.
obd-cli --port /dev/ttyUSB0 --baud <bitwise-baud> probe
#    expect: adapter id (clone string), protocol "SAE J1850 VPW",
#    battery = bench 12 V (ATRV).

# 2. Without a vehicle, data requests time out — correct behavior:
obd-cli --port /dev/ttyUSB0 dtc        # expect: NO DATA / bus-init failure

# 3. Phase 1 exit test, in the Yukon: same command set with the adapter in
#    the DLC. (docs/PLAN.md §9 Phase 1 exit criteria)
```

If `probe` gets garbage or silence: try `--baud 9600`; check TX/RX for a
swap (symptom: adapter never answers but its LED blinks); recheck GND.

## Refresh-rate limits (VPW + ELM327 physics)

- The bus is 10.4 kbaud. One Mode-01 request (~7 B) + reply (~8 B) is ~15 ms
  of wire time; with turnaround, one full PID exchange is realistically
  **30–60 ms**.
- Single-parameter ceiling: ~10 polls/s practical. Multi-parameter: aggregate
  ~5–10 values/s; per-parameter freshness with a ~20-PID rotation lands
  **under 1 Hz** — confirmed by the owner's own captures (RPM changed
  0.35×/s over a 49-min drive, docs/research/yukon-car-scanner-captures.md).
- The BT radio adds 10–30 ms of jitter per exchange — the USB mod removes it.
- ELM327 multi-PID requests (`010D0C`) fetch several PIDs per exchange on
  genuine firmware; **test whether this clone honors it** (obd-sim already
  supports the code path either way).
- Practical targets: 3–5 key gauges at 2–5 Hz each; a full ~20-PID sweep
  every few seconds. The Phase 2 poll scheduler (PLAN §9) is designed around
  exactly this budget: poll only what's displayed, timestamp every value.

## Bidirectional?

- Diagnostics are **already bidirectional** — every read is a request/response.
  This adapter can clear DTCs (mode 04, confirmation-gated in obd-cli), read
  VIN (mode 09), and — via header configuration (`ATSH 6C 10 F1`) — send GM
  **Mode 22** enhanced-data requests. That is the entire Phase 2 plan, and
  the PIC18F25K80 firmware class supports the needed AT commands. No hardware
  change required; the "configuration" is AT commands from our stack.
- **Actuation** (J1979 mode 2F I/O control, forced solenoids etc.): the
  adapter can *send* such requests, but whether a 1996 Yukon PCM honors mode
  2F must be verified on the vehicle first (ledger S2 discipline: no
  assumed PIDs/modes). Until verified: unimplemented.
- **PCM flashing (Phase 3)**: not on this adapter. Flash writes need
  deterministic low-level bus timing and a kernel handshake; that is the
  purpose-built DIY VPW interface, bench-validated with Bitwise. This ELM
  adapter remains the logging/diagnostics path — by design, per PLAN §9.

## Reversibility & the parts bin

- The VD1022 daughterboard is not harmed by unplugging — keep it. It is the
  ready-made BT-SPP path for the Android app later (Android supports SPP;
  macOS does not, which is why BLE is on the platform matrix).
- Nothing on the main board is modified. The whole conversion is "which
  bridge sits on the BT header".
