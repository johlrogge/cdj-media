# ADR-025: Read extended cues (PCO2) and phrases (PSSI)

## Status

Accepted (2026-12-14). Issues #7 and #8, phase 3 (0.5.0). Extends ADR-024's `TrackAnalysis`.

## Context

- **Hot cues:** the `.DAT` PCOB holds hot cues A–C and memory cues, without names or colours.
  rekordbox writes an `.EXT` file per track, and its PCO2 tag holds the same cues *plus*:
  - hot cues D–H;
  - cue comments (names);
  - hot-cue colours;
  - memory and loop colours;
  - quantized loop sizes.
- **Phrases:** PSSI ("song structure") holds rekordbox's phrase analysis.
- **MDMA's needs:** cue names and colours, all eight hot cues (#7), and the track's structure
  (MDMA M9).
- **Layouts:** from djl-analysis (format reference), checked against the local fixtures.

### PCO2 (in `.EXT`)

Tag header:
- `type` u32 at 0x0c: 0 for memory cues, 1 for hot cues;
- `count` u16 at 0x10, then u16 0;
- PCP2 entries from `len_header` (0x14).

PCP2 entry (big-endian; offsets from the entry start):

| bytes | field | meaning |
|---|---|---|
| 0..4 | fourcc | `PCP2` |
| 4..8 | len_header | 0x10 |
| 8..12 | len_entry | the entry's total length |
| 12..16 | hot_cue | 0 for a memory cue, else 1 = A … 8 = H |
| 16 | kind | 1 for a position, 2 for a loop |
| 17..20 | unknown | 0x0003e8 |
| 20..24 | time | ms |
| 24..28 | loop_time | ms, for loops |
| 28 | color_id | memory and loop colour: 0 none, else a colour table row |
| 29..36 | unknown | 0x01 then zeros |
| 36..38, 38..40 | loop numerator, denominator | quantized loop size; 0 when unquantized |
| 40..44 | len_comment | bytes; 0 for no comment |
| 44.. | comment | UTF-16BE with a trailing NUL |
| then 1 | color_code | hot-cue palette index; 0 for the default |
| then 3 | red, green, blue | hot-cue RGB, as used by the player's LEDs |
| rest | unknown | kept |

- **Short entries are valid.** An entry that ends before the comment has no comment and no
  hot-cue colour. One that ends before the colour bytes has no hot-cue colour.
- **Fixtures:** all four rekordbox exports have one PCO2 tag of each type per track.
  - Entries are 88 bytes long; real-stick also has one of 44 bytes.
  - The colour bytes sit at `0x2c + len_comment`, which settles djl-analysis's text vs diagram.
  - Hot cues A, B and C carry RGB `ff 00 17` (red), `00 c4 ff` (blue) and `33 ff 00` (green)
    with `color_code` 0, on all four exports.
  - No fixture has comments, loops, hot cues D–H or memory colours. Those parts are
    verified by unit tests from the reference until a rekordbox fixture exists (see
    Consequences).

### PSSI (in `.EXT`)

Header:
- `len_entry_bytes` u32 at 0x0c, 24 (a u32, as djl-analysis has it: reading a u16 there fails
  on every real tag);
- `count` u16 at 0x10;
- `mood` u16 at 0x12: 1 high, 2 mid, 3 low;
- `end_beat` u16 at 0x1a;
- `bank` u8 at 0x1e.

Each entry is 24 bytes:

| bytes | field |
|---|---|
| 0..2 | index (1-based) |
| 2..4 | beat |
| 4..6 | kind |
| 7, 9, 19 | k1, k2, k3 |
| 11 | b |
| 12..18 | beat2, beat3, beat4 |
| 21 | fill |
| 22..24 | fill beat |

The other bytes are unknown and kept.

**Masking.** Everything from 0x12 to the tag's end is XORed with
`(base[i mod 19] + count) mod 256`, where `i` counts from byte 0x12 and
`base = CB E1 EE FA E5 EE AD EE E9 D2 E9 EB E1 E9 F3 E8 E9 F4 E1`. Verified: all 159 PSSI tags
on real-stick and hw1 unmask to consecutive indexes 1..n and a valid mood.
- Moods: 102 high, 53 mid, 4 low.
- Banks: all 0 (default).

**Phrase labels by mood:**
- **High:** 1 Intro, 2 Up, 3 Down, 5 Chorus, 6 Outro.
  - Intro, Chorus and Outro get their variant (1 or 2) from k1.
  - Up gets its variant from k2/k3: 00 → 1, 01 → 2, 10 → 3.
- **Mid:** 1 Intro, 2–7 Verse 1–6, 8 Bridge, 9 Chorus, 10 Outro.
- **Low:** 1 Intro, 2–4 Verse 1, 5–7 Verse 2, 8 Bridge, 9 Chorus, 10 Outro.

**Banks:** 0 default (Cool), 1 Cool, 2 Natural, 3 Hot, 4 Subtle, 5 Warm, 6 Vivid, 7 Club 1,
8 Club 2.

## Decision

- **`anlz` gets lossless typed tags:** `ExtendedCues` (PCO2) and `SongStructure` (PSSI).
  - They are decoded and encoded per ADR-004: unknown bytes are kept, and every real tag must
    round-trip byte for byte.
  - PSSI is stored unmasked in the model and masked again on encode.
  - These become typed `Tag` variants. They stop being `Raw`.
- **`stick::TrackAnalysis` grows additively:**
  - Cues come from PCO2 when the `.EXT` has one, else from the `.DAT` PCOB, so hot cues D–H
    appear.
  - `HotCue` gains `name: Option<String>` and `color: Option<CueColor>`; `MemoryCue` gains
    `name` and `color`.
  - Loops carry their end and their quantized size.
  - `CueColor { code: u8, rgb: Option<(u8, u8, u8)> }` for hot cues, and a colour row id for
    memory cues and loops. Everything is in music terms; no fourccs.
  - `TrackAnalysis.phrases: Option<Phrases>`, where `Phrases { mood, bank, end_beat,
    phrases: Vec<Phrase { beat, kind: PhraseKind, fill_beat: Option<u16> }> }`.
    - `PhraseKind` is resolved per mood, e.g. `Intro(1)`, `Up(3)`, `Verse(4)`, `Chorus(2)`,
      `Bridge`, `Down`, `Outro(1)`, or `Unknown(u16)`.
    - The raw kind and flags stay reachable in `anlz`.
- **Finding the `.EXT`:** it is the `.DAT`'s sibling with the same stem.
  - A missing `.EXT` is `None` for the extended parts, not an error.
  - An `.EXT` that exists but doesn't read or decode is an error naming it. There is no
    silent fallback.
- **PCO2 or PCOB, decided per list:** the hot cues come from PCO2 if the `.EXT` has a hot
  PCO2, else from the `.DAT` PCOB; memory cues are decided the same way.
- **Loops** gain `loop_size: Option<(u16, u16)>`, set when both numerator and denominator
  are non-zero.

## Why

- **PCO2 first:** it is a superset of PCOB, and rekordbox's own players prefer it.
- **Masking inside the codec:** callers never see obfuscated bytes.

## Consequences

- **A golden-master fixture is still needed:** an export from rekordbox of one track with:
  - hot cues A–H with names (one of them non-ASCII) and custom colours;
  - a hot loop;
  - a named, coloured memory cue;
  - a memory loop.

  Until then, those code paths are verified against the reference layout only.
- **Writing PCO2 and PSSI** (for MDMA-built sticks) is out of scope. The NXS reads PCOB.
