# BT ELM327 (B02 V1.5) → USB/serial conversion

Goal: bench/laptop use over USB instead of Bluetooth, keeping the adapter
reversible. Reference photos (local only): `picture reference/` — B02 V1.5 S
V2.0 main board + blue VD1022 BT daughterboard + a CY-BT-05 BT module.

## What the unit actually is

| Part | Function |
|---|---|
| Green main board (B02 V1.5 S V2.0) | COB ELM327 clone ("v1.5" firmware class), 5V LDO (SOT-223 "8015"), vehicle-side protection. Speaks plain TTL UART. |
| Blue daughterboard (VD1022) | Bluetooth-SPP module = a **BT↔UART bridge** only. Radio in, UART out — no ELM logic on it. |
| CY-BT-05 module (spare) | BT5.0 SPP module, same 6-pin UART class — mates with the same header (shown in photos). |
| J4/J5 headers | UART + power from the main board to whichever BT bridge is fitted. |

The ELM clone and the vehicle transceivers never touch the radio directly —
everything goes through that UART. Replacing the BT bridge with a USB-TTL
bridge changes nothing about the protocol layer. Our `obd-cli` already speaks
this exact thing: `--port` = serial, default 38400 baud (ELM default per the
ELM327 datasheet).

## Rule zero: identify before soldering

Pin numbering/order is not assumed from photos — measure it. The board has
silkscreen (J4/J5 area, R14/R17...) but cell-phone photos don't resolve pin
labels reliably, and mis-wiring TX/RX on an unknown level is how adapters die.

1. **Power the board from the bench**: 12 V into the DLC connector
   (pin 16 = +12 V, pins 4/5 = ground) from a bench PSU. This is the stock
   power path and keeps every onboard regulator happy. ATRV will then read
   the bench 12 V — which is exactly what the Phase 3 write-gate wants to
   practice against.
2. **Multimeter pass** on the header pins (relative to a known GND — the
   regulator tab / DLC 4/5):
   - 0 V → GND
   - steady ~5 V or ~3.3 V → VCC (note which!)
   - idle-high (~3.3 V or ~5 V) → UART candidates (UART idles high)
   - floating/0 V, no data → module control pins (EN/KEY/STATE)
3. **Bitwise pass** (this is what the rig is for): probe the two UART
   candidate pins at once, pair the phone, open a BT serial terminal app,
   send `ATI\r`:
   - The pin that bursts with `41 54 49` ("ATI") the moment you send =
     **data INTO the ELM** (BT-TX side) → **bridge TX connects here**.
   - The pin that bursts with `45 4C 4D ...` ("ELM327 v1.5") right after =
     **data OUT of the ELM** → **bridge RX connects here**.
   - Confirm 8N1 and the baud in Bitwise (expect 38400; some clones run
     9600 — whatever Bitwise decodes is the truth, and that number goes in
     this doc and in `obd-cli --baud`).

## The conversion

Any USB-TTL bridge (CH340 / CP2102 / FT232) with **common ground**:

```
USB bridge          Main board header
-----------         -----------------
GND      ---------- GND
TXD      ---------- pin that carried "ATI"   (ELM's UART input)
RXD      ---------- pin that carried "ELM…"  (ELM's UART output)
(bridge VCC stays on its own USB 5 V — the board is powered from 12 V DLC)
```

Level notes (all measured values go here once Bitwise has spoken):

- If the ELM-side lines idle at 5 V: CH340@5 V is the safe bridge (it also
  accepts 3.3 V inputs). CP2102@5 V tolerates it too.
- If the lines idle at 3.3 V: any bridge works; 3.3 V-supplied CH340 is fine,
  5 V CH340 is also fine (its inputs read 3.3 V reliably).
- The blue VD1022 board is 3.3 V logic by nature, and the stock design feeds
  it from this same header — so the header is very likely 3.3 V-side UART,
  possibly with series resistors toward the 5 V PIC. Measure, then wire.
- Do not feed header VCC from the bridge; let the board's own regulator do
  its job. Only GND must be shared.

## Bring-up sequence

```sh
# 1. Adapter alone (no vehicle): the ELM answers AT commands regardless.
obd-cli --port /dev/ttyUSB0 --baud <bitwise-baud> probe
#    expect: adapter id (ELM327 v1.5 clone string), protocol "SAE J1850 VPW",
#    battery = bench 12 V (ATRV).

# 2. Without a vehicle, data requests time out — this is correct behavior:
obd-cli --port /dev/ttyUSB0 dtc        # expect: NO DATA / bus-init failure

# 3. Phase 1 exit test, in the Yukon: same command set with the adapter in
#    the DLC. (docs/PLAN.md §9 Phase 1 exit criteria)
```

If `probe` gets garbage or silence: try `--baud 9600`; check TX/RX for a
swap (symptom: adapter never answers but its LED blinks); recheck GND.

## Reversibility & the parts bin

- The VD1022 daughterboard is not harmed by unplugging — keep it. It is the
  ready-made BT-SPP path for the Android app later (Android supports SPP;
  macOS does not, which is why BLE is on the platform matrix).
- The CY-BT-05 spare is a cleaner SPP/BLE module if the blue board's radio
  ever misbehaves.
- Nothing on the main board is modified. The whole conversion is "which
  bridge sits on J4/J5".
