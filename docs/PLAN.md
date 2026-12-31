# obd2-suite — Project Plan

Homebrew, open-source (MIT) OBD2 logging and tuning suite.
Vehicle: 1996 GMC Yukon (OBD2, SAE J1850 VPW on DLC pin 2, 10.4 kbaud, bus idles high ~12 V,
dominant pulled low ~0–4 V). Later: LS1B/"0411" PCM swap on the same bench.

Status: **Phase 0 done; Phase 1 in progress** (core+CLI+sim built, tested against
sim; Flutter app pending Flutter SDK install). Real-vehicle captures from the
Yukon archived and analyzed: see docs/research/yukon-car-scanner-captures.md.

---

## 1. Non-negotiable rules (verbatim from user) and how the design enforces them

| Rule (verbatim) | Enforcement mechanism in the design |
|---|---|
| "Never invent PIDs, addresses or keys: cite a source or mark them unverified." | Every parameter/checksum/sequence definition lives in a user-editable file and **requires** `source` (citation string) and `verified` fields. The loader **refuses** entries missing a source. `params/gm-mode22.toml` ships **empty** (skeleton + docs only) until entries have real citations. Seed/key algorithms are implemented only from cited, public documentation; otherwise the write path stays locked with an `unverified` marker. Unknown bytes seen in captures are logged as observations — never auto-promoted into definitions. |
| "Writing requires a saved full read, checksum validation, a battery voltage check and my confirmation." | A hard **WriteGate state machine** (§8) that cannot be bypassed from any UI (CLI or Flutter): saved full read (sha256 pinned) → fresh re-read diff == 0 → checksum validates → battery voltage ≥ threshold (adapter `ATRV` measurement, cross-checked vs Mode 01 PID 0x42) → typed confirmation including the OS ID → write → read-back verify. Every step logged to an append-only transaction log. |
| "Build a simulator and tests." | `obd-sim` (§7) models an ELM327 + synthetic VPW vehicle, scriptable scenarios, fault injection; test pyramid (§7.3) runs on every target via the same transport seam. |
| "Plan first, then wait for approval." | This document. Each phase has an explicit gate: **you approve before the next phase starts**, and again before any real-vehicle write ever happens (Phase 3). |

Additional standing policies:

- **Clean-room vs PCM Hammer.** Research done (2026-12-30): PCM Hammer is GPL-3.0 for its PC
  applications, but its **kernels** (code that runs *on* the PCM to perform reads/writes) are under a
  special non-open "PCM Hammer Kernels License" — usable only with PCM Hammer itself; use outside it,
  including ports, requires a paid license. The E98 kernel is the sole GPL exception and does not
  apply to VPW PCMs. Consequence: **zero code reuse from PCM Hammer** (either part), and we do not
  read its source while implementing. Phase 3 studies its *documentation* (README/wiki, pcmhacking.net
  forum docs, observed behavior) and reimplements from documented standards + our own captures.
- Phase 2+ capture files from the real Yukon become regression fixtures (traffic logs) for tests.

---

## 2. Decisions (made 2026-12-30)

| Decision | Choice |
|---|---|
| Stack | **Flutter UI (Dart) + Rust core over FFI** (flutter_rust_bridge). A Rust CLI (`obd-cli`) is kept as the bench/dev tool from Phase 1. |
| License | **MIT** (whole repo). No feature locks, no keys, no phone-home. |
| Phase 1 transports | **USB serial, Bluetooth Classic (SPP), Bluetooth LE.** (WiFi/TCP exists internally as the simulator backend, not as a vehicle transport.) |

## 3. Architecture

```
        Flutter app (Dart)                     obd-cli (Rust)            obd-sim (Rust)
     dashboards, gauges, replay          raw terminal, bench work      ELM327+VPW model
              \                              |        |                   |
          [flutter_rust_bridge FFI]          |        +------- tests -----+
                    \                        |               (over TCP / PTY)
                 +———— obd-core (Rust) ————————————————————————————————+
                 |   session runner (connect, init, poll, log, replay) |
                 |   protocols: elm327 AT client · j1979 · gm-mode22   |
                 |              · vpw-raw (Phase 3)                    |
                 |   param DB: TOML loader + formula interpreter       |
                 |   safety: WriteGate state machine (Phase 3)         |
                 |   checksum toolkit (Phase 3, sourced algos only)    |
                 +——————————————————————+——————————————————————————————|
                                        |  Transport trait = byte stream + control lines
              +------------+------------+-----------+----------------+
              |            |            |           |                |
           serial       BT SPP         BLE        TCP/PTY      Android-injected
        (serialport) (OS-bound COM/   (btleplug   (simulator   (Dart opens USB-serial
                     rfcomm, or      desktop;    & tests;      or BT socket via Flutter
                     Android RFComm  Flutter BT   any OS,      plugins and pipes bytes
                     via plugin)     plugin on    incl.        into the same core)
                                     Android)     Android)
```

Key points:

- **The Rust core never talks to an OS Bluetooth/USB stack directly on Android.** Android has no
  tty-style serial devices and requires its own BT/USB APIs. So the core defines a
  `Transport` trait (async byte stream + open/close/control). Desktop transports open in Rust;
  Android transports are opened by Dart plugins (e.g. usb-serial-for-android,
  flutter_bluetooth_serial, flutter_blue_plus) and **injected** into the core over FFI.
  Protocol logic stays 100% shared and testable everywhere.
- **BT Classic SPP on desktop = OS-level serial binding**, no BT stack code in Rust:
  Windows exposes paired SPP devices as outgoing COM ports; Linux via `rfcomm bind`.
  macOS has **no SPP API** — documented as unsupported there (BLE covers macOS).
- BLE service UUIDs vary by dongle (0xFFF0/0xFFE0-style, Nordic UART-style). The client
  **discovers services at runtime and probes**, never hardcodes one UUID as an assumption.
- The Flutter UI exists from Phase 1 (thin: raw terminal + DTC + live PIDs) so the FFI/BT plumbing
  on Android is de-risked early instead of being discovered late.

## 4. Repository layout

```
obd2-suite/
├─ docs/            this plan, research notes (each fact cited), platform notes
├─ core/            Rust workspace
│  ├─ obd-core/     library: transports trait, protocols, params, logging, safety
│  ├─ obd-cli/      raw-terminal / bench CLI (Phase 1+)
│  ├─ obd-sim/      simulator server (TCP / PTY)
│  └─ ffi/          flutter_rust_bridge glue (API surface exposed to Dart)
├─ app/             Flutter UI (Linux, Windows, macOS aarch64, Android)
├─ params/          user-editable definition files (see §5)
│  ├─ j1979.toml        standard PIDs — sourced: SAE J1979 / ISO 15031-5
│  ├─ gm-mode22.toml    GM enhanced — SHIPS EMPTY until entries carry citations
│  └─ checksums.toml    Phase 3 — checksum algorithms, sourced only
├─ scenarios/       simulator scenario files (YAML)
├─ tests/           golden transcripts, fixtures, real-capture regression logs
└─ .github/         CI: fmt/clippy/test on Linux, Windows, macOS(aarch64); Android build
```

## 5. Parameter definition format (TOML, user-editable)

Simple cases use scale/offset; complex ones use a tiny expression language over bytes A,B,C,D…
(evaluated by a small interpreter in `obd-core` — no arbitrary code execution, fully unit-tested).

```toml
# j1979.toml — sourced from SAE J1979 / ISO 15031-5 (summarized in ELM327 datasheet §"OBD Protocols")
[[parameter]]
id = "m01_0c_rpm"
name = "Engine RPM"
mode = 0x01
pid = 0x0C
bytes = 2
formula = "(A*256 + B) / 4"          # SAE J1979, Mode 01 PID 0x0C
unit = "rpm"
source = "SAE J1979 (Mode 01 PID table); ISO 15031-5"
verified = true

[[parameter]]
id = "m01_42_voltage"
name = "Control module voltage"
mode = 0x01
pid = 0x42
bytes = 2
formula = "(A*256 + B) / 1000"
unit = "V"
source = "SAE J1979 (Mode 01 PID 0x42)"
verified = true

# gm-mode22.toml — EVERY entry must carry a source; entries without one are rejected by the loader.
# Example of the required shape (illustrative schema only — not a shipped definition):
# [[parameter]]
# id = "gm_1940_tft"
# name = "Transmission fluid temp"
# mode = 0x22
# pid = 0x1940
# extra = 0x01                      # GM requires a trailing data-rate byte on Mode 22 (see §10, S1)
# bytes = 1
# formula = "A - 40"
# unit = "C"
# source = "<citation, e.g. gmtnation VPW thread + GM service manual data-stream list>"
# verified = false                  # promoted only after confirmation on the Yukon
```

`verified` has three states: `true` (standard/cited + confirmed), `false` (cited community source,
not yet confirmed on this vehicle), `unverified` (no citation — **loader refuses**).

## 6. Logging & replay

- **Traffic log** (everything on the wire, from Phase 1): JSONL, one record per frame/line:
  `{ts, dir: "tx"|"rx"|"note", raw: "<hex>", dec: {…}}` plus schema version. Human-readable
  hexdump sidecar optional. Replay = same file fed back through the decoder — the CLI, the app,
  and the tests all consume the same format.
- **CSV logging** (Phase 2): wide format — one column per polled parameter (`id`, plus a header
  comment block with names/units/sources and the param-file hash), monotonic ms timestamps,
  gaps preserved (empty cell ≠ interpolated value).
- **Replay viewer** (Phase 2): scrub through a CSV/traffic log in the app and CLI; same decoding
  path as live data (decoders are pure functions of definitions + bytes).

## 7. Simulator and tests

### 7.1 `obd-sim`
- Emulates an ELM327 adapter + a synthetic VPW vehicle at **message level** with realistic 10.4 kbaud
  cadence (bit-level fidelity belongs to the Phase 3 hardware work, validated on the bench rig).
- Implements: init handshake (ATZ/ATE0/ATL0/ATS0/ATH1/ATSP2/ATDP/ATI…), header-inclusive responses,
  `NO DATA`, `UNABLE TO CONNECT`, `BUS INIT…OK`, multiline responses, Mode 01/03/04/09, GM Mode 22
  with the header and trailing data-rate byte (§10 S1), VIN, battery-voltage trends.
- **Scenario files (YAML)**: supported-PID bitmaps, DTC lists, per-PID value curves, misfire
  counters, error injection (timeouts, garbled frames, dropped links, checksum corruption).
- Server modes: **TCP** (every platform incl. the Android app) and **Unix PTY** (desktop CLI realism).
- Phase 3 extension: 0411 flash model — image blob + documented read/write sequences + checksum
  behavior + seed/key **only per documented, cited algorithm**.

### 7.2 Bench tie-in (existing equipment)
- Bitwise logic analyzer + Arduino crystal-referenced square-wave/UART rig: in Phase 3, the DIY VPW
  interface firmware is validated **bit-timing-first** against the rig before it ever touches a bus.
  K-line 10400 8N1 and VPW 10.4 kbaud are both async-serial-readable by Bitwise; VPW's PWM-in-time
  (VPW uses variable pulse widths, not fixed-bit UART — an important distinction for the Phase 3
  decoder/firmware) is asserted/captured by the rig.

### 7.3 Test pyramid
1. **Unit**: frame codecs, ELM response parsing (incl. `SEARCHING`, multiline, `STOPPED`),
   formula interpreter, CSV round-trip, log schema, WriteGate transitions.
2. **Property/fuzz**: parsers fed arbitrary bytes → structured error, never panic, never silently
   mis-decode (garbage in ⇒ error out).
3. **Integration**: obd-core + CLI + Flutter-app-core vs obd-sim over TCP and PTY; scripted
   scenarios incl. fault injection; replay determinism (same log ⇒ same decode).
4. **Golden transcripts**: real captures from the Yukon become fixtures (with your OK).
5. **Phase 3**: checksum property tests vs documented vectors; WriteGate refusal-path matrix
   (every precondition violated ⇒ refused); full simulated flash cycle (read→edit→checksum→
   write→verify) in the sim.
6. **CI**: Linux + Windows + macOS(aarch64) build/test; Android build job.

## 8. Write safety — the gate (Phase 3; DTC-clear gets a lightweight version in Phase 1)

```
IDLE
 └─ read --full ─→ READ_SAVED          (bin + meta: sha256, ts, adapter, protocol, OS ID)
 └─ fresh re-read ─→ DIFF_ZERO         (re-read must match the saved read byte-for-byte)
 └─ checksum pass ─→ CHECKSUM_OK       (all documented checksum regions of the target image;
                                       algorithm must exist in checksums.toml with a citation,
                                       else REFUSED: "unverified checksum definition")
 └─ ATRV ≥ threshold ─→ VOLTAGE_OK     (default ≥ 12.0 V, configurable; cross-check Mode 01 0x42;
                                       PCM Hammer's own public docs recommend 12.5–14 V bench
                                       supply, ~1 A — our defaults follow that guidance)
 └─ typed confirmation ─→ ARMED        (user types OS ID + confirm phrase; CLI or Flutter dialog)
 └─ write ─→ WRITING                   (progress, cancellable until committed stage)
 └─ read-back verify ─→ VERIFIED       (read-back diff == 0; else explicit failure banner)
```
- Any failed precondition ⇒ hard abort; no partial-path bypass from any UI.
- Append-only **transaction log** (JSONL): every read/write/verify with hashes, voltages, diffs.
- The simulator write path touches only scratch copies — exercised in tests, never flagged as "real".
- Mode 04 (clear DTCs) in Phase 1: less strict, but still requires a typed confirmation.

## 9. Phases, deliverables, exit criteria

### Phase 0 — Bootstrap (tiny)
git init; MIT LICENSE; commit this plan; README stub; CI skeleton.
**Gate: you approve the plan (and any edits to it).**

### Phase 1 — Raw terminal, traffic log, DTCs, standard PIDs
Deliverables: `obd-core` + transports (serial, SPP-via-OS-binding, BLE), ELM327 AT client
(protocol locked to J1850 VPW = ELM protocol 2, per ELM327 datasheet), raw terminal passthrough,
traffic logging, DTC read 03/07/0A + gated clear (04), `j1979.toml` (modes 01/09 incl. RPM 0x0C,
speed 0x0D, module voltage 0x42, VIN via 09 02 — all sourced to SAE J1979), `obd-sim` + scenarios,
`obd-cli` on all desktops, Flutter shell on **all four targets** (FFI proof, Android included).
**Exit criteria:** all tests green incl. Android-app-against-TCP-sim; on the bench: sim sessions
clean; on the real Yukon: BUS INIT OK, VIN matches plate, DTCs read, RPM/speed/voltage sane vs
dashboard and a multimeter, traffic log saved and replayed byte-identically.

### Phase 2 — GM Mode 22, gauges, CSV logging, replay
Deliverables: gm-mode22 module (addressing per §10 S1, confirmed on-vehicle before any `verified:
true`), capture-driven PID harvest workflow (`observe → propose w/ citation → you approve →
verify on vehicle`), poll scheduler aware of the ~10.4 kbaud bus budget (realistically a handful
of values per second aggregate on VPW — confirmed by capture analysis: per-parameter freshness
< 1 Hz, see docs/research), CSV logging, replay viewer, Flutter gauges
(custom dial widgets) + virtual dashboards, GM sim scenario. `gm-mode22.toml` grows only with
cited entries.
CSV logging includes **auxiliary channels** (GPS lat/long/alt/speed from the phone on Android,
injected via the same platform seam as Bluetooth) — with a **location-redaction export**
("share without location") from day one, since the owner logs GPS intentionally.
**Exit criteria:** a logged drive produces a complete CSV; full replay in UI; every displayed PID
traceable to a sourced definition; scheduler respects bus budget (no dropped/overlapping frames).

### Phase 3 — 0411 read, table editing, checksum, write
Deliverables, in strict order:
1. **Research gate (before any implementation):** study PCM Hammer *docs/wiki/forum documentation
   and behavior only — no source reading*; survey pcmhacking.net and GM community documentation;
   produce `docs/research/pcm-0411.md` with a citation for every claim: read/write message
   sequences, checksum algorithm(s) + regions, seed/security-key algorithm (if any), flash layout.
   Anything uncited stays unimplemented and marked `unverified` (the UI will say so explicitly).
2. **DIY VPW interface firmware** (bench): validated against the Arduino rig + Bitwise for bit
   timing before touching a bus. ELM327 remains the read/logging path; writes go through the
   purpose-built interface only (decided finally in the research gate).
3. **Read:** full flash → `.bin` + `.meta` (sha256 pinned), verify by re-read.
4. **Table editor:** edit on a **copy**, never the original; table layouts come from cited
   community definition files (attribution kept) or our own documented reverse-engineering of
   *our own* spare PCM's image; invented addresses are forbidden by the loader, same as PIDs.
5. **Checksum:** validate/fix per sourced algorithm(s) in `checksums.toml`.
6. **Write:** full WriteGate (§8) through the DIY interface; read-back verify; transaction log.
**Exit criteria:** complete read→edit→checksum→write→verify cycle on a **bench spare 0411**
(acquire one before any vehicle work), including every WriteGate refusal path demonstrated;
vehicle writes only after bench pass **and** your per-write confirmation.

### Later / non-goals (for now)
Polish Android BLE/SPP UX; J1850 PWM or ISO 9141-2 decoders beyond what Bitwise already covers;
J2534 pass-through support; cloud anything. None of these block the mission.

**Candidate future phases (community-driven, from GMT400 interest):**
- **ALDL support (160-baud and 8192-baud)** — pre-1996 GM trucks (OBD1 / OBD1.5).
  The transports and logging layers are protocol-agnostic by design, so this is
  a new protocol module + definitions file (`aldl.toml`), same citation rules.
  ALDL 8192 is extensively community-documented; still: every address/PID gets
  a source or it doesn't load, and nothing is implemented against hardware we
  can't test (sourcing a pre-96 truck or a bench ECM comes before that phase).
- **Other OBD2 tooling** (free-form): freeze-frame viewers, readiness-monitor
  reports, smog-check prep mode. Scope decided when Phase 2 lands.

## 10. Known unknowns — verification ledger (must be resolved with citations before implementation)

| # | Unknown | Plan to resolve |
|---|---|---|
| S1 | GM Mode 22 addressing on the Yukon: header `6C 10 F1` (priority/style, target PCM $10, source tool $F1) and the **mandatory trailing `01` data-rate byte**. Community-corroborated (fastfieros VPW protocol page; gmtnation Class2/J2187 + VPW data threads; planetisuzoo header breakdown; behind SAE J2178-1/J2190). | Confirm on the Yukon with real captures in Phase 2 before any `verified: true`. |
| S2 | Yukon's actual Mode 22 PID set + formulas (1996 GM truck PCM ≠ later P01/P59 sets). | GM service manual data-stream list + captures + community threads; per-PID citations; `verified` promotion workflow. |
| S3 | 0411 read/write sequences, checksum algorithm(s), seed-key algorithm, flash layout. | Phase 3 research gate (docs only, no PCM Hammer source); uncited items stay disabled. |
| S4 | ELM327 clone variance (v1.5 vs v2.x AT-set differences). | Runtime capability probe (ATI + feature queries); degrade gracefully. |
| S5 | Exact J1850 VPW bit/pulse timings for the DIY interface. | SAE J1850 by citation + community docs + **bench measurement** on the Arduino rig (crystal-referenced) — timing implemented only after rig validation. |
| S6 | GM-specific DTC text for manufacturer codes. | GM service manual DTC index (sourced table); unknown codes shown raw, never guessed. |

## 11. Risks

| Risk | Mitigation |
|---|---|
| Bricking the PCM (Phase 3) | Bench spare 0411 before vehicle; full WriteGate; saved reads; sim-tested cycle; per-write confirmation. |
| SAE standards are paywalled (J1850/J2178-1/J2190/J1979) | Cite the standard by number where it is the authority; implement only what community docs + our captures confirm; mark `verified: capture` after on-vehicle confirmation. |
| ELM327 clone firmware quirks | Capability probe; conservative AT usage; sim covers both "good" and "weird" firmware profiles. |
| macOS Bluetooth limits (no SPP) | BLE as the macOS path; matrix documented; no silent feature claims. |
| flutter_rust_bridge version churn | Pin versions; FFI surface kept small and typed; CI builds all targets. |
| Single-wire VPW noise (bench vs vehicle) | Phase 2 captures double as fixtures; timing margins measured with the rig in Phase 3. |

## 12. Sources consulted for this plan

- PCM Hammer README + Apps/COPYING.txt + CONTRIBUTING.md (github.com/PcmHammer/PcmHammer):
  app = GPL-3.0; kernels = custom non-open license, paid license required outside PCM Hammer; E98
  kernel GPL-3 exception. Bench-power guidance (12.5–14 V, ~1 A) from their public docs.
- fastfieros.com "VPW Communication Protocol" — J1850 3-byte header bit breakdown, mode list
  (incl. Mode 22 by-PID, responses = request+0x40), functional addresses 6A/6B, physical IDs
  PCM=$10, tool=$F1.
- gmtnation.com threads "VPW-Bus Scantool-Accessible Vehicle Data" and "Class2, J1850-VPW, J2187":
  Mode 22 examples (`22 1940 01` → `6C F1 10 62 19 40 …`), mandatory `01` data-rate byte,
  `ATSH 6C 10 F1` usage, J2178-1 reference.
- planetisuzoo.com thread: header `6C 10 F1 22 12 01` worked example + header-bit decode.
- ELM Electronics ELM327 datasheet (freely distributed PDF): AT command set, protocol numbers
  (2 = SAE J1850 VPW, 10.4 kbaud), ATRV, header handling, Mode 01/09 examples.
- SAE standards (cited by number; paywalled): J1979 / ISO 15031-5 (legislated modes + PIDs),
  J2178-1 (header formats), J2190 (enhanced test modes incl. Mode 22), J1850 (bus), J2012/ISO
  15031-6 (DTCs).
- Real-world VPW throughput context (a handful of values/sec on 10.4 kbaud): CYD-OBD2 project
  notes + bus math; our scheduler measures and adapts regardless.

## 13. Rough effort (part-time, honest ranges)

P0: minutes. P1: 2–4 weeks. P2: 3–5 weeks. P3 research: 2–3 weeks (reading + docs; no code).
P3 implementation: 4–8 weeks incl. interface firmware + bench rig validation. Gates between all.
