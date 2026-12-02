# PadVibe MIDI coverage research (2026-12-02)

Goal: PadVibe should be triggerable/controllable from the Yamaha DM3, RODECaster (Pro II / Duo) and other common controllers, with MIDI Learn capturing everything those devices can send.

Verification legend used throughout:
- **[V]** verified in an authoritative page fetched/seen during this research (URL given).
- **[S]** seen only in a search snippet or secondary/community source.
- **[U]** from general MIDI knowledge, NOT verified here. Treat as unverified until checked against the spec or a MIDI monitor.
- **not documented** = the source consulted does not give it. No values are invented in this document.

---

## 0. Current PadVibe MIDI support (baseline, from the task brief)

| Message | Status | Behaviour |
|---|---|---|
| Note On/Off | handled | trigger pad (`10000 + ch*200 + note`) |
| Control Change (7-bit) | handled | trigger pad (`30000 + ch*200 + cc`) or fader = value/127 |
| Program Change | handled | trigger pad (`50000 + ch*200 + program`) |
| Channel/poly aftertouch | parsed, ignored | - |
| Pitch bend | parsed, ignored | - |
| SysEx, realtime, MMC, MSC, NRPN, 14-bit | not supported | - |
| MIDI output | not supported | input only |

Channel is 0-based in the ID. Stored in `Pad.midiNote` / `Fader.midiCc`.
Max existing ID is `50000 + 15*200 + 127 = 53127`, so everything above 53127 is free.

---

## 1. Yamaha DM3 / DM3 Standard (DM3 series; DM7/RIVAGE for comparison)

### 1.1 What is documented (DM3 Reference Manual, "MIDI Data Format")

Source: https://manual.yamaha.com/pa/mixers/dm3/rm/en-US/7398815499.html **[V]** (fetched).
Program Change screen: https://manual.yamaha.com/pa/mixers/dm3/rm/en-US/6296282763.html **[V]** (fetched).
Data lists (MIDI Implementation Chart, parameter lists): https://manual.yamaha.com/pa/mixers/dm3/dl/ (**not fetched**; linked from the manual, a Japanese data-list PDF also exists: https://de.yamaha.com/files/download/other_assets/7/1626437/dm3_ja_dl_a0.pdf, content not read) **[U]**.

| Message | Bytes | What the manual says |
|---|---|---|
| Control Change (Bn) | `Bn cc vv` (`1011nnnn`) | Received when "Control Change Rx" is ON and Rx Ch matches; sent on Tx Ch when an assigned parameter is operated and "Control Change Tx" is ON. Which parameter sits on which CC is a user-configurable table ("Control Change Event"), one table per MIDI channel in Multi mode. |
| Assignable CC numbers | - | 1-31, 33-95, 102-119. CC 0 and 32 reserved for Bank Select; CC 96-101 cannot be used. |
| ON/OFF parameters | - | Rx: 0-63 = Off, 64-127 = On. Tx: Off sent as 0, On sent as 127. |
| Fader parameters (two-CC "H"/"L") | two CCs (H and L) | Parameter value 0-1023 derived from a Control-H and Control-L pair. Manual table rows: H=0,L=0 -> 0; H=0,L=16 -> 1; H=0,L=112 -> 7; H=1,L=0 -> 8; H=64,L=0 -> 512; H=127,L=96 -> 1022; H=127,L=127 -> 1023. Consistent with `value = 8*H + floor(L/16)` (formula is an inference from the rows, not stated). **The H and L CC numbers are NOT fixed; the user picks the two CCs in the assignment table. This is not a standard CC n / n+32 pair.** |
| Program Change (Cn) | `Cn pp` | Rx recalls the scene memory mapped to that program number ("Program Change Event"); Tx sent when scene recalled and "Program change Tx" ON. |
| PC modes | - | **Single**: one Rx/Tx channel (Omni option = receive PC on any channel; Bank option = up to 16 banks addressed with Bank Select CCs). **Multi**: all 16 channels, each with its own program->scene table, Bank Select unusable; if a scene is assigned to several PC numbers, the smallest is sent per channel. |
| Bank Select | CC0 / CC32 | Used only as part of PC bank addressing in Single+Bank mode; cannot be assigned to parameters. |
| NRPN | - | **Not documented on the DM3 MIDI Data Format page.** (Older Yamaha DM1000/DM2000/01V96 consoles used NRPN, CC 99/98 + 6/38; DM3 page does not mention it.) |
| SysEx parameter change / remote | - | **Not documented on the page fetched.** The DM3 has a separate "DM3 Editor" and Yamaha publishes a SysEx/"Remote Control" style protocol for RCP-family consoles, but the DM3 doc content for it was not retrieved. |
| USB MIDI port details (port names, which of USB/MIDI-DIN carries what) | - | **Not documented on pages fetched.** |
| MIDI Remote / Custom fader bank / User Defined Keys -> send MIDI | - | **Not verified.** Searches did not surface any DM3 page showing UDK or custom fader bank sending MIDI. Do not promise it to users. |
| GPI | - | **Not verified** for DM3 (the DM3 range's I/O is not confirmed here). |

Related (RIVAGE PM, not DM3, shown for pattern only): "Using Program Changes to recall scenes" https://manual.yamaha.com/pa/mixers/RIVAGE_PM_series/en-US/5498118027.html **[S]**.

### 1.2 What a DM3 user can realistically do to trigger PadVibe pads

1. **Scene recall -> Program Change out (documented, reliable).** Enable Program Change Tx; each scene recall sends `Cn pp` on the Tx channel (Single) or per-channel (Multi). PadVibe already handles PC as pad trigger. Effort for PadVibe: none beyond making Learn capture it. Gotcha: in Multi mode a scene mapped to several PC numbers sends the *smallest* number per channel; with Bank on, a Bank Select CC0/CC32 is sent first (PadVibe ignores them today, which is fine, but PC numbers would then repeat across banks: see section 6, PC + bank).
2. **Parameter -> Control Change out (documented).** Any parameter assigned in the Control Change table is sent as a CC when changed (if CC Tx ON). On/Off parameters (mute, etc.) send 0 / 127: this maps directly to a PadVibe pad trigger (127 = press, 0 = release) and is already supported as CC trigger. Faders can be sent as 7-bit CC only if the table assigns one CC; the "Fader H/L" variant sends a **two-CC 10-bit** value (user-chosen CC numbers). For PadVibe faders: either map the H CC alone (coarse 0-127, i.e. `8*H` 0-1016 of 1023, resolution 1/128) or support an explicit "CC pair" (section 5).
3. Anything via SysEx/NRPN/UDK: **unverified**, do not target in v1.

Summary: DM3 is fully covered by existing note/CC/PC plus a better Learn UX (CC value 0->127 as press/release). The only gap is the optional H/L pair for hi-res faders.

---

## 2. RODECaster Pro (original), Pro II, Duo

Sources:
- Pro II / Duo MIDI triggers: https://help.rode.com/hc/en-us/articles/8565481010063-MIDI-Triggers-for-R%C3%98DECaster-Pro-II-Duo **[S]** (page returned HTTP 403 to fetch; content from search summary)
- Stream Deck guide: https://help.rode.com/hc/en-us/articles/14125408246159-Controlling-the-R%C3%98DECaster-Pro-II-Duo-with-the-Elgato-Stream-Deck **[S]**
- Pro (original): https://help.rode.com/hc/en-us/articles/8770479882127-MIDI-Triggers-for-R%C3%98DECaster-Pro **[not read, 403]**; guide https://rode.com/en/user-guides/rodecaster-pro/midi-control **(fetched, body text missing)**
- Smart Pads: https://rode.com/en-nz/user-guides/rodecaster-pro-ii/using-the-smart-pads **[S]**

| Topic | Finding | Status |
|---|---|---|
| USB MIDI device name | appears as "MIDI Function" in DAWs | [S] |
| Enable | Settings > MIDI Control (touchscreen: Settings > System > MIDI) | [S] |
| Pad messages by default | each pad ships with a pre-assigned message; default "Control Change on MIDI channel 1 starting at CC #0 for pad 1 bank 1, bank 2 pad 1 = CC #8" | [S], one support page; does not match the CC 35 reference below |
| Custom pad message | per pad: type (CC or Note), CC number / note number, MIDI channel, value; On only / Off only / both (On on press, Off on release) | [S] |
| Pad trigger *input* reference (RODE help page) | "CC 35" with channels 1-8 (Pro II) or 1-6 (Duo), acting on the currently selected pad bank | [S] |
| Bank select input | CC 0 values 0-7 on channel 1 (reference table) **vs.** Program Change channel 1 values 0-3 (Stream Deck guide, banks 1-4). Sources conflict | [S] conflicting |
| Two-way | unit also *receives* MIDI (pads/buttons controllable from software) | [S] |
| Fader / mute / mixer MIDI output | **not documented** in anything retrieved | not documented |
| MMC / transport | **not documented** in anything retrieved | not documented |

### 2.1 Implications for PadVibe

- The *outgoing* pad messages are user-configurable: the user can set each pad to CC or Note, any channel, any value. So PadVibe can be driven by a RODECaster using what it already supports; the unknown is only the *default* assignment, which must be learned by MIDI Learn rather than hard-coded.
- Channel differences per bank are **not verified**. If the default is "CC #0..#N all on channel 1" (one source) the channel is constant and CC number moves per bank/pad; if instead pads send per-pad channels the existing `ch*200 + n` encoding already distinguishes them (ch is part of the key). Either way the current scheme works as long as Learn captures (channel, number).
- Important: CC on release. RODECaster "both" mode sends On value then Off value. PadVibe's CC-trigger behaviour must be defined (see section 5.1: trigger on value >= 64 rising edge, ignore the off, optional "release" action).
- Do NOT hard-code any RODECaster CC numbers; they are configurable and conflicting in sources. Recommend a one-line help text: "Set the RODECaster pad to Custom > Note, then Learn".

---

## 3. Common controllers and protocols

### 3.1 Mackie Control (MCU) / HUI-style surfaces (Behringer X-Touch, Mackie MCU, many DAW surfaces)

Sources: RNCBC "Mackie Control MIDI Map" https://www.rncbc.org/drupal/files/Mackie%20Control%20MIDI%20Map.pdf (PDF text not extractable here; search snippet only) **[S]**; Linux-audio list thread quoting MCP spec https://lists.linuxaudio.org/hyperkitty/list/linux-audio-dev@lists.linuxaudio.org/message/L2ZUMNXWPLOMC3HXU7BUZNQNM2TLGCUR **[S]**; Apple Logic control surface guide https://help.apple.com/pdf/logicpro-css/en_US/logic-pro-control-surfaces-support-guide.pdf (not read).

| Control | Message | Status |
|---|---|---|
| Faders 1-8 | Pitch Bend, one MIDI channel per fader (ch 1-8), 14-bit (-8192..8176 in map) | [S] |
| Master fader | Pitch Bend on channel 9 | [S] |
| Fader touch | Note On/Off (note numbers per fader) | [S] touch exists; numbers not verified |
| Buttons (rec/solo/mute/select, transport) | Note On/Off, 127 on press and 0 on release (per MCU convention) | [U] values; button note numbers **not documented here** |
| V-Pots (encoders) | relative CC (commonly CC 16-23), 2's-complement-style relative values | [U], not verified |
| Display/LEDs | SysEx | out of scope (output) |

Consequence: faders-as-pitch-bend per channel is the strongest argument for **pitch bend as a fader source** (per-channel key `ch` fits the encoding).

### 3.2 Behringer X-Touch / X-Air, Akai APC/MPK/LPD, Novation Launchpad, Korg nanoKONTROL, Stream Deck

I did not find authoritative manual pages for these in the searches. Generally accepted behaviour (all **[U]**):

| Device class | Typical output | PadVibe coverage |
|---|---|---|
| Launchpad / APC / pad grids | Note On/Off for grid; CC for top/side buttons (Launchpad) | already covered |
| MPK / LPD pads and knobs | Notes (pads), CC (knobs), channel/poly aftertouch optionally | aftertouch missing |
| nanoKONTROL | CC for faders/knobs/buttons, user-assignable via editor | covered |
| X-Touch | MCU mode (3.1) or standard CC mode | MCU needs pitch bend |
| X-Air mixers | mainly OSC; MIDI port only for limited things | not verified, skip |
| Stream Deck + MIDI plugin (see RODE guide above for a third-party example) | whatever the plugin is configured to send: Note/CC/PC | covered |

State this plainly to the user: the learn feature should cover "whatever the device sends", not a per-device preset library.

### 3.3 Protocol facts needed for the design

| Item | Bytes | Source / status |
|---|---|---|
| 14-bit CC pairs | CC 0-31 = MSB, CC 32-63 = LSB (n+32). Value = `(msb<<7)|lsb`. Many sources say real devices rarely implement it and 7-bit vs 14-bit cannot be distinguished from the wire | [S] https://cmtext.indiana.edu/MIDI/chapter3_controller_change2.php, https://www.personal.kent.edu/~sbirch/Music_Production/MP-II/MIDI/midi_control_change_messages.htm |
| NRPN | `Bn 63 msb` (CC99), `Bn 62 lsb` (CC98), `Bn 06 vMSB` (CC6), optional `Bn 26 vLSB` (CC38). Increment/decrement CC96/CC97 | [S] (secondary refs; one lists 98/99 swapped, majority and my [U] knowledge: 99 = MSB, 98 = LSB) |
| RPN | CC101 (MSB) / CC100 (LSB) then CC6/CC38 | [S] same refs |
| Bank Select | CC0 (MSB) / CC32 (LSB) then Program Change; bank takes effect on the PC | [S] same refs; DM3 [V] |
| Pitch bend | `En lsb msb`, 14-bit, center = `00 40`, i.e. 8192 | [S] |
| Channel pressure | `Dn vv` | [U] |
| Poly pressure | `An note vv` | [U] |
| System realtime | clock `F8`, start `FA`, continue `FB`, stop `FC` | [U], ignore |
| MMC (MIDI Machine Control) | `F0 7F <dev> 06 <cmd> F7`, dev 00-7F, 7F = all | [S] https://en.wikipedia.org/wiki/MIDI_Machine_Control , Yamaha CL5 manual https://www.manualslib.com/manual/907139/Yamaha-Cl5.html?page=249 |
| MMC commands seen in sources | 01 Stop, 02 Play, 03 Deferred Play, 04 Fast Forward, 06 Record Strobe, 09 Pause | [S] (01-04 consistent across sources; 06 and 09 from a Yamaha CL5 snippet) |
| MMC Rewind (05), Record Exit (07) | | [U] not confirmed in retrieved results |
| MMC locate / shuttle | `F0 7F dev 06 44 ... F7` (locate), `06 47 03 sh sm sl` (shuttle, seen in one source) | [S]/[U], ignore |
| MIDI Show Control | `F0 7F <dev> 02 <cmd_fmt> <cmd> <data...> F7`, dev 0-126, 127 = all-call | [S] https://support.etcconnect.com/ETC/Consoles/Eos_Family/Software_and_Programming/Understanding_the_MSC_Commands_Eos_Family_Receives_and_Transmits , https://help.malighting.com/grandMA2/en/help/key_remote_control_msc.html , https://docs.dataton.com/guide/watchout/external-control/midi-show-control.html |
| MSC command format | `01` Lighting General (typical), others (sound = `10`, etc.) | [S] only 01 seen; **sound format number not verified here** ([U]: 0x10 = Sound General) |
| MSC commands seen in ETC docs | 01 GO, 02 STOP, 03 RESUME, 05 LOAD, 07 FIRE | [S] ETC; **sources conflict** (npm package lists 04 timed GO; Dataton lists 03 GO OFF, 04 RESET) |
| MSC cue number | ASCII string of digits and `.`, `00` separated from cue list/path, e.g. `F0 7F dev 02 01 01 <cue> 00 <list> F7` | [S] ETC example |

Conclusion on MSC: structure is solid, command codes vary by vendor/implementation, so PadVibe must match on *(device id, command format, command code, cue number string)* with learn-from-wire rather than baking in a table; the "known commands" list should be used only for display labels.

---

## 4. How other apps model MIDI trigger/learn

| App | Capture / learn behaviour | Source / status |
|---|---|---|
| QLab | Cue "MIDI trigger" has a "Capture" button that learns an incoming message. Trigger types: Note On/Off, Control Change, Program Change (QLab matches only the PC number, so Bank Select cannot combine into one trigger), MSC (device id default 0). Note-off is treated as note-on velocity 0. Velocity filter any / >0 / specific. Known capture quirks in forums. | [S] QLab Google group threads e.g. https://groups.google.com/g/qlab/c/jv5Z_kI9J4s , https://groups.google.com/g/qlab/c/eTVvxPcuIOM ; official docs not read |
| Ableton Live | MIDI Map mode: click control, move hardware, mapping created. CC mapped (relative modes available), notes/keys mappable via Key/MIDI map; pitch bend and channel pressure behave like CC for mapping but reported flaky by users | [S] https://www.ableton.com/fr/manual/midi-and-key-remote-control/ , Ableton forum threads |
| MainStage/Logic | "Learn" captures any controller message by type | [S] Apple support (Logic "Learning About Event Types") |
| Bitfocus Companion, SCS | Not found in searches | not verified |

Common model across tools that I'd copy: learn captures **the first complete message of any supported type** (not just the first byte); ignores noise (active sensing, clock); shows what it captured ("CC 22 ch 3") and lets the user switch interpretation; 14-bit/NRPN are an *opt-in* interpretation because they cannot be distinguished from plain CC on the wire.

---

## 5. Recommendation (prioritized)

Ranking = real-world usefulness for DM3/RODECaster/common controllers vs implementation effort.

| # | Add | Why | Effort |
|---|---|---|---|
| 1 | **Learn UX fixes on existing types**: show learned message type/channel/number; CC press/release semantics (rising edge >= 64 triggers; value 0 is release, not a trigger); note-off = release; PC + optional bank | DM3 sends CC 0/127 for on/off and PC for scenes; RODECaster "both" mode sends on+off. Prevents double-fires. Zero new protocol. | S |
| 2 | **Pitch bend as a fader source** (and pad trigger on threshold) | Mackie/X-Touch/MCU faders are pitch bend per channel, 14-bit. Already parsed. | S |
| 3 | **Channel pressure (and poly pressure) as fader/trigger** | MPK/pad controllers; already parsed. | S |
| 4 | **MSC (MIDI Show Control) GO/STOP/RESUME/LOAD** as pad triggers via SysEx | Theatre cue software (QLab, ETC, lighting consoles) emits MSC; very relevant to live-show sound. | M |
| 5 | **MMC transport** (Stop, Play, Pause, Rewind, FF) as pad triggers | Any DAW/mixer transport (DM3 family and Yamaha consoles document MMC in older models). | S-M (reuses SysEx matcher) |
| 6 | **14-bit CC pair as fader** (CC n + n+32 and the DM3 "user-chosen H/L pair") | High-resolution faders; DM3 two-CC faders. Opt-in. | M |
| 7 | **NRPN/RPN as fader/trigger** | Rare in the user's devices; DM3 NRPN **not documented**. Opt-in. | M |
| 8 | Generic SysEx byte-pattern trigger | Escape hatch for anything else (DM3 SysEx, vendor remote protocols) without reading specs. | M |
| 9 | Realtime (clock/start/stop) | Ignore. Not useful for pads. | skip |
| - | MIDI output (feedback LEDs/faders) | Out of scope of "learn all commands" (input only); note as follow-up decision for the user. | - |

Do first: 1, 2, 3 (cheap, covers MCU, DM3, RODECaster). Then 4, 5, 8 together (one SysEx parser). Then 6, 7.

---

## 6. Proposed generalized Trigger ID (backward compatible)

Existing, unchanged: `10000 + ch*200 + note`, `30000 + ch*200 + cc`, `50000 + ch*200 + program`. All existing values < 53200, so new ranges start above that.

Rules: `ch` 0-15 (0-based) as today. Numeric IDs stay in `Pad.midiNote` / `Fader.midiCc` (numbers). Keys that can't be numeric (SysEx pattern, MSC cue strings) go in one new optional string field (`midiKey`) and the numeric field holds a sentinel range.

| Kind | ID formula | Range | Notes |
|---|---|---|---|
| Note (existing) | `10000 + ch*200 + note` | 10000-13127 | |
| CC 7-bit (existing) | `30000 + ch*200 + cc` | 30000-33127 | |
| Program Change (existing) | `50000 + ch*200 + prog` | 50000-53127 | |
| Pitch bend | `70000 + ch` | 70000-70015 | no number; fader uses 14-bit value / 16383 |
| Channel pressure | `71000 + ch` | 71000-71015 | value/127 |
| Poly pressure | `72000 + ch*200 + note` | 72000-75127 | per-note pressure |
| PC with bank (optional) | no new range: keep the `50000` ID and store the bank in a separate optional field `midiBank` | - | Keeps ID space simple; avoids QLab's PC-only limitation. [design choice] |
| 14-bit CC pair | `100000 + ch*32 + msbCc` (msbCc 0-31, LSB assumed msbCc+32) | 100000-100511 | |
| 14-bit CC "custom pair" (e.g. DM3 H/L) | numeric ID `110000 + ch*16384 + hi*128 + lo`, hi/lo = CC numbers | 110000-372143 | only needed if user-chosen pair |
| NRPN | `400000 + ch*16384 + msb*128 + lsb` | 400000-662143 | |
| RPN | `700000 + ch*16384 + msb*128 + lsb` | 700000-962143 | |
| MMC | `1000000 + cmd` (cmd = byte after `06`) | 1000000-1000127 | device id ignored by default (7F or any) |
| MSC | `1100000` sentinel + `midiKey` string `"<cmdFmt>:<cmd>:<cue>[:<list>]"` e.g. `"01:01:12.5"` (values are examples of the format, not claims of the real codes) | 1100000 | device id optional filter `dev=` |
| Raw SysEx | `1200000` sentinel + `midiKey` = hex string of the body between F0 and F7, `?` allowed as wildcard nibble/byte | 1200000 | |

Size note: IDs reach ~1.2M, which fits i32 and JS `number`; if the Rust type is `u16` or JSON schema bounds it, widen to `u32`. **Unknown: check the Rust and storage type of `midiNote`/`midiCc`** (not verified against the code in this task).

Matching rules (backend):
- A trigger = `(kind, key)`; the backend keeps a map `id -> [targets]`. SysEx/MSC/MMC are parsed into `(kind,key)` before lookup, so UI/storage only handles opaque IDs.
- A message may legitimately produce several candidate IDs (a CC can be a plain CC, an element of a 14-bit pair, and part of an NRPN). Resolve by *what the user configured*: the lookup tries registered IDs only; assembly state (below) is kept only for CCs that some registered binding needs.

---

## 7. Learn flow changes

1. Learn arms a "capture next" state in the backend (`midi_learn_start(target)`), not only "next note/cc/pc".
2. Collect events for a short window (~250 ms) and then decide: single-message types resolve immediately (Note On, PC, pitch bend with change > threshold, channel pressure, MMC, MSC, SysEx).
3. CC resolution: capture first CC; if followed within the window by CC (n+32) with same channel -> offer "14-bit"; if preceded by CC99/CC98 then CC6 (and optionally CC38) -> offer "NRPN msb/lsb"; otherwise plain CC. Emit a `learn-result` with `{kind, ch, number, key, alternatives[]}` so the UI can show "CC 22 ch 3 (or 14-bit pair 22/54)" and let the user pick.
4. Pitch bend / aftertouch continuous sources: require a movement threshold (e.g. 2 distinct values or span > 4 steps) so a resting pitch wheel does not hijack Learn.
5. Ignore: clock `F8`, active sensing `FE`, any realtime, MIDI input from a device the user did not enable. Optionally filter hit by selected input device.
6. MSC/SysEx: learn displays decoded text (e.g. "MSC GO cue 12.5 (device 1)") and the hex; user can toggle "any device id".
7. Targets: pads accept any trigger kind; faders accept continuous kinds (CC, 14-bit CC, pitch bend, pressure, NRPN); learn must reject binding a SysEx-only trigger to a fader (or allow with value fixed to 100%).
8. Provide a "MIDI monitor" line in the learn dialog (last message type/channel/data) to help users diagnose devices whose defaults are unknown (RODECaster and DM3 both user-configurable).

---

## 8. 14-bit / NRPN value assembly and smoothing

Assembly (per input port, per channel, per pair; all state in the MIDI thread):
- **14-bit CC pair**: keep `msb[ch][n]`, `lsb[ch][n]`. On MSB (n < 32): update value with last known LSB (or 0 if none); emit immediately (devices send MSB first then LSB, so emitting on MSB gives fast response, LSB refines). On LSB: recompute and emit. Value = `(msb<<7)|lsb`, normalized by 16383.
- **NRPN**: per channel state `{param_msb, param_lsb, data_msb, data_lsb, selected:bool}`. CC99/98 set the parameter and mark selected; CC6 sets data MSB and emits; CC38 sets data LSB and emits. If only CC6 is ever received (7-bit NRPN, as DM-class synths often do), emit on CC6 with LSB = 0 and scale by 127 or 16383 depending on whether an LSB has been seen for that param (auto-detect, fixed after first LSB). Reset `selected` on RPN null (101=127,100=127) [U].
- **Increment/decrement** CC96/97 on NRPN: ignore (marked not needed).
- Interleaving: CC messages from different channels can interleave on USB; keep state per channel.
- Timeouts: if LSB doesn't follow MSB within ~5 ms, the emit-on-MSB behaviour already handled it, no timer needed.

Smoothing for faders (only continuous sources: 14-bit, NRPN, pitch bend, 7-bit CC faders that jitter):
- Normalize to `0.0-1.0` as f32.
- One-pole low-pass applied in the audio-control path, not the MIDI thread: `y += a*(x-y)` with `a` about 0.2-0.35 per control tick (~5 ms), skipped when `|x-y| < 1/16383`; snap when within epsilon.
- Coalesce updates: events within a tick overwrite (the repo already has an `events.rs` coalescing test file, reuse that mechanism for UI notifications).
- Deadband/hysteresis ~1 LSB for 7-bit sources to avoid flutter (Behringer/Mackie faders jitter by one step).
- Takeover/pickup (soft takeover) is a user-facing decision, not implemented here.

Relative encoders (V-Pots, "relative CC", DM3 not documented): not covered; mention as unknown-format; add only if requested [U].

---

## 9. Risks and unknowns

1. **DM3 NRPN / SysEx / UDK / custom fader bank / GPI / USB port behaviour**: none documented in the pages I could read (only Control Change and Program Change in the "MIDI Data Format" page). The DM3 data list (MIDI Implementation Chart, param-to-number tables) was not read. Do not claim DM3 NRPN/SysEx support.
2. **DM3 fader CC H/L**: user-chosen CC numbers, 10-bit value (0-1023); the DM3 itself does not use CC n/n+32. Pair support must be configurable, not assumed to be n+32.
3. **RODECaster details are secondary**: Rode help pages returned 403 so the "CC 35, channels 1-8 (Pro II) / 1-6 (Duo)", "bank select CC0 vs PC 0-3" and "default CC #0..., channel 1" claims are from search summaries and *conflict* in places. Pads are user-reassignable (CC/Note, channel, value). Mixer fader/mute output not documented; MMC not documented.
4. **Mackie Control/HUI button note numbers, V-Pot CCs, touch notes**: not verified; only "faders = pitch bend per channel 1-8, master ch 9" and "touch via notes" are supported by sources.
5. **MSC command numbers conflict across vendors** (ETC 01/02/03/05/07 vs npm package and Dataton lists). Sound command format value, sub-command layouts (timed GO etc.) not verified. Use learn-from-wire and wildcarded matching.
6. **MMC**: 01-04, 06, 09 seen in sources; 05 and 07 not confirmed. Devices commonly send MMC with device id 7F or a configured id.
7. **Learn ambiguity**: plain CC vs 14-bit vs NRPN cannot be distinguished from a single message; learn heuristic can misclassify (e.g. CC 6/38 used as ordinary knobs, CC 32-63 as ordinary controls).
8. **ID type width**: new IDs reach about 1.2M; confirm Rust/serde type of `midiNote`/`midiCc` (not checked) and any DB column.
9. **Backward compat**: old IDs unchanged; new fields optional (`midiKey`, `midiBank`); older app versions reading a newer file will see unknown IDs and simply never match.
10. **SysEx handling**: `midir` ignores SysEx by default on some backends via `Ignore::SysEx`; the input connection must be created with SysEx not ignored, and large dumps need a length cap (not verified against the repo code or midir docs in this task).
11. **Latency/jitter**: pitch bend and 14-bit streams from fast faders can burst; use the existing coalescing path.
12. **QLab/Ableton behaviours** drawn from community threads and one manual page; Companion and SCS not researched successfully.

## 10. Source list

- Yamaha DM3 Reference Manual, "MIDI Data Format": https://manual.yamaha.com/pa/mixers/dm3/rm/en-US/7398815499.html [V]
- Yamaha DM3 Reference Manual, "MIDI (Program Change) screen": https://manual.yamaha.com/pa/mixers/dm3/rm/en-US/6296282763.html [V]
- Yamaha DM3 Data Lists index: https://manual.yamaha.com/pa/mixers/dm3/dl/ [not read]
- RODE MIDI Triggers (Pro II / Duo): https://help.rode.com/hc/en-us/articles/8565481010063-MIDI-Triggers-for-R%C3%98DECaster-Pro-II-Duo [S]
- RODE Stream Deck guide: https://help.rode.com/hc/en-us/articles/14125408246159-Controlling-the-R%C3%98DECaster-Pro-II-Duo-with-the-Elgato-Stream-Deck [S]
- RODECaster Pro MIDI control: https://rode.com/en/user-guides/rodecaster-pro/midi-control [not retrieved]
- ETC Eos MSC commands: https://support.etcconnect.com/ETC/Consoles/Eos_Family/Software_and_Programming/Understanding_the_MSC_Commands_Eos_Family_Receives_and_Transmits [S]
- grandMA2 MSC: https://help.malighting.com/grandMA2/en/help/key_remote_control_msc.html [S]
- Dataton WATCHOUT MSC: https://docs.dataton.com/guide/watchout/external-control/midi-show-control.html [S]
- MIDI Machine Control (Wikipedia): https://en.wikipedia.org/wiki/MIDI_Machine_Control [S]
- MIDI Association universal SysEx list: https://midi.org/midi-1-0-universal-system-exclusive-messages [not read]
- Mackie Control MIDI map (rncbc): https://www.rncbc.org/drupal/files/Mackie%20Control%20MIDI%20Map.pdf [S]
- Controller change reference: https://cmtext.indiana.edu/MIDI/chapter3_controller_change2.php [S]
- Ableton manual MIDI remote: https://www.ableton.com/fr/manual/midi-and-key-remote-control/ [S]
- QLab list threads: https://groups.google.com/g/qlab/c/jv5Z_kI9J4s [S]
