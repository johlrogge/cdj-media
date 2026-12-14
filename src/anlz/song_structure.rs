//! `PSSI`: rekordbox's phrase analysis ("song structure"), in `.EXT` files (ADR-025).
//!
//! Offsets are from the start of the tag; all integers are big-endian.
//!
//! | bytes              | field             | meaning                                    |
//! |--------------------|-------------------|--------------------------------------------|
//! | 0..12              | common            | `PSSI`, `len_header` (0x20 or more), `len_tag` |
//! | 0x0c..0x10         | `len_entry_bytes` | 24: the length of an entry                 |
//! | 0x10..0x12         | `count`           | number of entries                          |
//! | 0x12..0x14         | `mood`            | 1: high, 2: mid, 3: low                    |
//! | 0x14..0x1a         | `unknown2`        | not understood                             |
//! | 0x1a..0x1c         | `end_beat`        | the beat where the last phrase ends        |
//! | 0x1c..0x1e         | `unknown3`        | not understood                             |
//! | 0x1e               | `bank`            | lighting bank: 0 default, 1 Cool … 8 Club 2 |
//! | 0x1f               | `unknown4`        | not understood                             |
//! | 0x20..`len_header` | header tail       | not documented; kept verbatim              |
//! | `len_header`..     | entries           | `count` entries of 24 bytes, then a tail   |
//!
//! An entry ([`PhraseEntry`]):
//!
//! | bytes  | field                         |
//! |--------|-------------------------------|
//! | 0..2   | `index` (1-based)             |
//! | 2..4   | `beat`                        |
//! | 4..6   | `kind`                        |
//! | 7, 9, 19 | `k1`, `k2`, `k3`            |
//! | 11     | `b`                           |
//! | 12..18 | `beat2`, `beat3`, `beat4`     |
//! | 21     | `fill`                        |
//! | 22..24 | `fill_beat`                   |
//!
//! Bytes 6, 8, 10, 18 and 20 are not understood and kept.
//!
//! **Masking.** Everything from 0x12 to the tag's end is XORed with
//! `(MASK[i mod 19] + count) mod 256`, where `i` counts from byte 0x12. This module stores
//! the unmasked values, unmasks on decode and masks again on encode, so callers never see
//! masked bytes.

use super::FourCc;
use super::tag::{Frame, write_frame};
use crate::bytes::{Reader, Writer};
use crate::error::{DecodeContext, DecodeError, DecodeErrorKind, EncodeError};

/// Documented `len_header` of a `PSSI` tag.
const LEN_HEADER: u32 = 0x20;

/// The length of an entry, and the value of `len_entry_bytes`.
const ENTRY_LEN: u16 = 24;

/// The base of the mask over bytes 0x12 to the tag's end (ADR-025).
const MASK: [u8; 19] = [
    0xcb, 0xe1, 0xee, 0xfa, 0xe5, 0xee, 0xad, 0xee, 0xe9, 0xd2, 0xe9, 0xeb, 0xe1, 0xe9, 0xf3, 0xe8,
    0xe9, 0xf4, 0xe1,
];

/// XORs `bytes`, which start `start` bytes after offset 0x12, with the mask of a tag of
/// `count` entries. Applying it twice gives back the bytes.
fn mask(bytes: &mut [u8], start: usize, count: u16) {
    // Only the low byte of `count` matters, mod 256.
    let add = count.to_be_bytes()[1];
    for (i, byte) in (start..).zip(bytes.iter_mut()) {
        *byte ^= MASK[i % MASK.len()].wrapping_add(add);
    }
}

/// One phrase: an entry of a [`SongStructure`], stored unmasked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PhraseEntry {
    index: u16,
    beat: u16,
    kind: u16,
    k1: u8,
    k2: u8,
    k3: u8,
    b: u8,
    beat2: u16,
    beat3: u16,
    beat4: u16,
    fill: u8,
    fill_beat: u16,
    /// Bytes 6, 8, 10, 18 and 20.
    unknown: [u8; 5],
}

impl PhraseEntry {
    /// A phrase numbered `index`, starting at `beat`, of the raw `kind`, with every flag,
    /// beat and unknown byte 0.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PSSI is in scope (ADR-025)"
        )
    )]
    pub(crate) fn new(index: u16, beat: u16, kind: u16) -> Self {
        Self {
            index,
            beat,
            kind,
            k1: 0,
            k2: 0,
            k3: 0,
            b: 0,
            beat2: 0,
            beat3: 0,
            beat4: 0,
            fill: 0,
            fill_beat: 0,
            unknown: [0; 5],
        }
    }

    /// Replaces the flags `k1`, `k2` and `k3`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PSSI is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_flags(mut self, k1: u8, k2: u8, k3: u8) -> Self {
        (self.k1, self.k2, self.k3) = (k1, k2, k3);
        self
    }

    /// Replaces `b`, `beat2`, `beat3` and `beat4`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PSSI is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_beats(mut self, b: u8, beat2: u16, beat3: u16, beat4: u16) -> Self {
        (self.b, self.beat2, self.beat3, self.beat4) = (b, beat2, beat3, beat4);
        self
    }

    /// Replaces `fill` and `fill_beat`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PSSI is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_fill(mut self, fill: u8, fill_beat: u16) -> Self {
        (self.fill, self.fill_beat) = (fill, fill_beat);
        self
    }

    /// Replaces the not-understood bytes 6, 8, 10, 18 and 20.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_unknown(mut self, unknown: [u8; 5]) -> Self {
        self.unknown = unknown;
        self
    }

    /// `index` (bytes 0..2): the phrase's number, from 1.
    pub fn index(&self) -> u16 {
        self.index
    }

    /// `beat` (bytes 2..4): the beat the phrase starts on.
    pub fn beat(&self) -> u16 {
        self.beat
    }

    /// The raw `kind` (bytes 4..6), whose meaning depends on the mood.
    pub fn kind(&self) -> u16 {
        self.kind
    }

    /// `k1` (byte 7): in high mood, picks variant 1 or 2 of Intro, Chorus and Outro.
    pub fn k1(&self) -> u8 {
        self.k1
    }

    /// `k2` (byte 9): in high mood, with `k3`, picks the variant of Up.
    pub fn k2(&self) -> u8 {
        self.k2
    }

    /// `k3` (byte 19): in high mood, with `k2`, picks the variant of Up.
    pub fn k3(&self) -> u8 {
        self.k3
    }

    /// `b` (byte 11), not fully understood: how many of `beat2` to `beat4` are used.
    pub fn b(&self) -> u8 {
        self.b
    }

    /// `beat2` (bytes 12..14).
    pub fn beat2(&self) -> u16 {
        self.beat2
    }

    /// `beat3` (bytes 14..16).
    pub fn beat3(&self) -> u16 {
        self.beat3
    }

    /// `beat4` (bytes 16..18).
    pub fn beat4(&self) -> u16 {
        self.beat4
    }

    /// `fill` (byte 21): non-zero when the phrase ends in a fill-in.
    pub fn fill(&self) -> u8 {
        self.fill
    }

    /// `fill_beat` (bytes 22..24): the beat the fill-in starts on.
    pub fn fill_beat(&self) -> u16 {
        self.fill_beat
    }

    /// The not-understood bytes 6, 8, 10, 18 and 20.
    pub fn unknown(&self) -> [u8; 5] {
        self.unknown
    }

    /// Reads one unmasked entry; the caller checks that 24 bytes are there.
    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let [
            i0,
            i1,
            b0,
            b1,
            t0,
            t1,
            u6,
            k1,
            u8_,
            k2,
            u10,
            b,
            x0,
            x1,
            y0,
            y1,
            z0,
            z1,
            u18,
            k3,
            u20,
            fill,
            f0,
            f1,
        ] = r.array().context("PSSI entry")?;
        Ok(Self {
            index: u16::from_be_bytes([i0, i1]),
            beat: u16::from_be_bytes([b0, b1]),
            kind: u16::from_be_bytes([t0, t1]),
            k1,
            k2,
            k3,
            b,
            beat2: u16::from_be_bytes([x0, x1]),
            beat3: u16::from_be_bytes([y0, y1]),
            beat4: u16::from_be_bytes([z0, z1]),
            fill,
            fill_beat: u16::from_be_bytes([f0, f1]),
            unknown: [u6, u8_, u10, u18, u20],
        })
    }

    /// Writes the entry unmasked.
    fn encode(&self, w: &mut Writer) {
        let [u6, u8_, u10, u18, u20] = self.unknown;
        w.u16_be(self.index);
        w.u16_be(self.beat);
        w.u16_be(self.kind);
        w.bytes(&[u6, self.k1, u8_, self.k2, u10, self.b]);
        w.u16_be(self.beat2);
        w.u16_be(self.beat3);
        w.u16_be(self.beat4);
        w.bytes(&[u18, self.k3, u20, self.fill]);
        w.u16_be(self.fill_beat);
    }
}

/// The `PSSI` tag: rekordbox's phrase analysis, stored unmasked (ADR-025).
///
/// The raw `mood`, `bank` and phrase kinds are kept here;
/// [`stick::Phrases`](crate::stick::Phrases) names them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SongStructure {
    mood: u16,
    unknown2: [u8; 6],
    end_beat: u16,
    unknown3: [u8; 2],
    bank: u8,
    unknown4: u8,
    header_tail: Vec<u8>,
    entries: Vec<PhraseEntry>,
    body_tail: Vec<u8>,
}

impl SongStructure {
    /// A song structure of the raw `mood` and `bank`, ending at `end_beat`, with every
    /// unknown 0.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PSSI is in scope (ADR-025)"
        )
    )]
    pub(crate) fn new(mood: u16, bank: u8, end_beat: u16, entries: Vec<PhraseEntry>) -> Self {
        Self {
            mood,
            unknown2: [0; 6],
            end_beat,
            unknown3: [0; 2],
            bank,
            unknown4: 0,
            header_tail: Vec::new(),
            entries,
            body_tail: Vec::new(),
        }
    }

    /// Replaces the not-understood header fields `unknown2` to `unknown4`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_unknowns(
        mut self,
        unknown2: [u8; 6],
        unknown3: [u8; 2],
        unknown4: u8,
    ) -> Self {
        (self.unknown2, self.unknown3, self.unknown4) = (unknown2, unknown3, unknown4);
        self
    }

    /// Replaces the unmasked header bytes after the documented header
    /// (`0x20..len_header`).
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_header_tail(mut self, header_tail: Vec<u8>) -> Self {
        self.header_tail = header_tail;
        self
    }

    /// Replaces the unmasked body bytes after the last entry.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_body_tail(mut self, body_tail: Vec<u8>) -> Self {
        self.body_tail = body_tail;
        self
    }

    /// The raw `mood` (offset 0x12): 1 high, 2 mid, 3 low.
    pub fn mood(&self) -> u16 {
        self.mood
    }

    /// The raw lighting `bank` (offset 0x1e): 0 default, 1 Cool … 8 Club 2.
    pub fn bank(&self) -> u8 {
        self.bank
    }

    /// `end_beat` (offset 0x1a): the beat where the last phrase ends.
    pub fn end_beat(&self) -> u16 {
        self.end_beat
    }

    /// The phrases, in file order.
    pub fn entries(&self) -> &[PhraseEntry] {
        &self.entries
    }

    /// `unknown2` (offsets 0x14 to 0x19), not understood.
    pub fn unknown2(&self) -> [u8; 6] {
        self.unknown2
    }

    /// `unknown3` (offsets 0x1c and 0x1d), not understood.
    pub fn unknown3(&self) -> [u8; 2] {
        self.unknown3
    }

    /// `unknown4` (offset 0x1f), not understood.
    pub fn unknown4(&self) -> u8 {
        self.unknown4
    }

    /// Unmasked header bytes after the documented header (`0x20..len_header`); empty when
    /// built.
    pub fn header_tail(&self) -> &[u8] {
        &self.header_tail
    }

    /// Unmasked body bytes after the last entry; empty when built.
    pub fn body_tail(&self) -> &[u8] {
        &self.body_tail
    }

    pub(crate) fn decode(frame: Frame<'_>) -> Result<Self, DecodeError> {
        frame.require_len_header(LEN_HEADER, "PSSI len_header")?;
        let Frame { header, body, .. } = frame;
        let mut fixed = header;
        let len_entry_at = fixed.position();
        let len_entry_bytes = fixed.u32_be().context("PSSI len_entry_bytes")?;
        if len_entry_bytes != u32::from(ENTRY_LEN) {
            return Err(DecodeError::new(
                len_entry_at,
                "PSSI len_entry_bytes",
                DecodeErrorKind::InvalidValue,
            ));
        }
        let count_at = fixed.position();
        let count = fixed.u16_be().context("PSSI count")?;

        // One mask runs from 0x12 through the header's rest and on through the body.
        let header_at = fixed.position();
        let mut header_bytes = fixed.take_rest().to_vec();
        mask(&mut header_bytes, 0, count);
        let mut body = body;
        let body_at = body.position();
        let mut body_bytes = body.take_rest().to_vec();
        mask(&mut body_bytes, header_bytes.len(), count);

        let mut header = Reader::with_base(&header_bytes, header_at);
        let mood = header.u16_be().context("PSSI mood")?;
        let unknown2 = header.array().context("PSSI unknown2")?;
        let end_beat = header.u16_be().context("PSSI end_beat")?;
        let unknown3 = header.array().context("PSSI unknown3")?;
        let bank = header.u8().context("PSSI bank")?;
        let unknown4 = header.u8().context("PSSI unknown4")?;
        let header_tail = header.take_rest().to_vec();

        let mut body = Reader::with_base(&body_bytes, body_at);
        let complete = body.remaining() / usize::from(ENTRY_LEN);
        if usize::from(count) > complete {
            return Err(DecodeError::new(
                count_at,
                "PSSI count",
                DecodeErrorKind::LengthMismatch {
                    declared: u64::from(count),
                    actual: u64::try_from(complete).unwrap_or(u64::MAX),
                },
            ));
        }
        let entries = (0..count)
            .map(|_| PhraseEntry::decode(&mut body))
            .collect::<Result<_, _>>()?;
        let body_tail = body.take_rest().to_vec();
        Ok(Self {
            mood,
            unknown2,
            end_beat,
            unknown3,
            bank,
            unknown4,
            header_tail,
            entries,
            body_tail,
        })
    }

    pub(crate) fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        let count = u16::try_from(self.entries.len()).map_err(|_| EncodeError::LengthOverflow {
            context: "PSSI count",
        })?;
        // Everything from 0x12 on, unmasked, then masked in one go.
        let mut rest = Writer::new();
        rest.u16_be(self.mood);
        rest.bytes(&self.unknown2);
        rest.u16_be(self.end_beat);
        rest.bytes(&self.unknown3);
        rest.u8(self.bank);
        rest.u8(self.unknown4);
        rest.bytes(&self.header_tail);
        let header_len = rest.position();
        for entry in &self.entries {
            entry.encode(&mut rest);
        }
        rest.bytes(&self.body_tail);
        let mut rest = rest.into_inner();
        mask(&mut rest, 0, count);
        let (header, body) = rest.split_at(header_len);
        write_frame(
            w,
            FourCc::PSSI,
            |w| {
                w.u32_be(u32::from(ENTRY_LEN));
                w.u16_be(count);
                w.bytes(header);
                Ok(())
            },
            |w| {
                w.bytes(body);
                Ok(())
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anlz::tag::read_frame;

    /// The tag starts at this offset in every test, so offsets are absolute.
    const AT: u64 = 0x40;

    /// The mask's base as ADR-025 gives it, for building masked bytes by hand.
    const BASE: [u8; 19] = [
        0xcb, 0xe1, 0xee, 0xfa, 0xe5, 0xee, 0xad, 0xee, 0xe9, 0xd2, 0xe9, 0xeb, 0xe1, 0xe9, 0xf3,
        0xe8, 0xe9, 0xf4, 0xe1,
    ];

    /// One hand-built entry, unmasked, with made-up unknown bytes so the test proves they
    /// are kept.
    fn entry(index: u16, beat: u16, kind: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&index.to_be_bytes());
        out.extend_from_slice(&beat.to_be_bytes());
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(&[0x61, 1, 0x62, 0, 0x63, 2]); // u6 k1 u8 k2 u10 b
        out.extend_from_slice(&(beat + 4).to_be_bytes());
        out.extend_from_slice(&(beat + 8).to_be_bytes());
        out.extend_from_slice(&(beat + 12).to_be_bytes());
        out.extend_from_slice(&[0x64, 1, 0x65, 1]); // u18 k3 u20 fill
        out.extend_from_slice(&(beat + 14).to_be_bytes());
        assert_eq!(out.len(), 24);
        out
    }

    /// A PSSI tag by hand: `len_header` 0x20 plus `header_tail`, the unmasked fields from
    /// 0x12 on, then `body`, masked with `count` as ADR-025 describes.
    fn pssi(count: u16, mood: u16, header_tail: &[u8], body: &[u8]) -> Vec<u8> {
        let len_header = 0x20 + header_tail.len() as u32;
        let mut out = b"PSSI".to_vec();
        out.extend_from_slice(&len_header.to_be_bytes());
        out.extend_from_slice(&(len_header + body.len() as u32).to_be_bytes());
        out.extend_from_slice(&24u32.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        let mut masked = mood.to_be_bytes().to_vec();
        masked.extend_from_slice(&[0x81, 0x82, 0x83, 0x84, 0x85, 0x86]); // unknown2
        masked.extend_from_slice(&500u16.to_be_bytes()); // end_beat
        masked.extend_from_slice(&[0x91, 0x92]); // unknown3
        masked.push(3); // bank
        masked.push(0x93); // unknown4
        masked.extend_from_slice(header_tail);
        masked.extend_from_slice(body);
        for (i, byte) in masked.iter_mut().enumerate() {
            *byte ^= BASE[i % 19].wrapping_add(count as u8);
        }
        out.extend(masked);
        out
    }

    fn decode(bytes: &[u8]) -> Result<SongStructure, DecodeError> {
        let mut padded = vec![0xee; AT as usize];
        padded.extend_from_slice(bytes);
        let mut r = Reader::new(&padded);
        r.bytes(AT as usize).unwrap();
        SongStructure::decode(read_frame(&mut r)?)
    }

    fn encode(structure: &SongStructure) -> Vec<u8> {
        let mut w = Writer::new();
        structure.encode(&mut w).unwrap();
        w.into_inner()
    }

    fn err(bytes: &[u8]) -> (u64, &'static str, DecodeErrorKind) {
        let e = decode(bytes).unwrap_err();
        (e.offset, e.context, e.kind)
    }

    #[test]
    fn the_hand_built_mask_starts_with_the_adrs_bytes() {
        // Mood 1 (`00 01`) of a tag of 2 entries: `00 ^ (cb + 2)`, `01 ^ (e1 + 2)`.
        let bytes = pssi(2, 1, &[], &[entry(1, 1, 1), entry(2, 33, 2)].concat());
        assert_eq!(bytes[0x12..0x14], [0xcd, 0xe2]);
    }

    #[test]
    fn a_masked_tag_decodes_unmasked_and_round_trips() {
        let body = [entry(1, 1, 1), entry(2, 33, 2), entry(3, 65, 5)].concat();
        let bytes = pssi(3, 1, &[], &body);
        let structure = decode(&bytes).unwrap();
        assert_eq!(structure.mood(), 1);
        assert_eq!(structure.bank(), 3);
        assert_eq!(structure.end_beat(), 500);
        assert_eq!(structure.unknown2(), [0x81, 0x82, 0x83, 0x84, 0x85, 0x86]);
        assert_eq!(structure.unknown3(), [0x91, 0x92]);
        assert_eq!(structure.unknown4(), 0x93);
        let indexes: Vec<u16> = structure.entries().iter().map(PhraseEntry::index).collect();
        assert_eq!(indexes, [1, 2, 3]);
        let second = &structure.entries()[1];
        assert_eq!((second.beat(), second.kind()), (33, 2));
        assert_eq!((second.k1(), second.k2(), second.k3()), (1, 0, 1));
        assert_eq!(second.b(), 2);
        assert_eq!(
            (second.beat2(), second.beat3(), second.beat4()),
            (37, 41, 45)
        );
        assert_eq!((second.fill(), second.fill_beat()), (1, 47));
        assert_eq!(second.unknown(), [0x61, 0x62, 0x63, 0x64, 0x65]);
        assert_eq!(encode(&structure), bytes);
    }

    #[test]
    fn the_mask_depends_on_the_count_and_tails_are_kept_unmasked() {
        let body = [entry(1, 1, 1), vec![0xa1, 0xa2]].concat();
        let bytes = pssi(1, 2, &[0xb1, 0xb2, 0xb3], &body);
        let structure = decode(&bytes).unwrap();
        assert_eq!(structure.mood(), 2);
        assert_eq!(structure.header_tail(), [0xb1, 0xb2, 0xb3]);
        assert_eq!(structure.body_tail(), [0xa1, 0xa2]);
        assert_eq!(structure.entries()[0].index(), 1);
        assert_eq!(encode(&structure), bytes);
    }

    #[test]
    fn built_structures_round_trip() {
        let structure = SongStructure::new(
            3,
            8,
            1_024,
            (1..=21)
                .map(|i| {
                    PhraseEntry::new(i, i * 32, i % 11)
                        .with_flags(1, 0, 1)
                        .with_beats(1, 2, 3, 4)
                        .with_fill(1, i * 32 + 28)
                })
                .collect(),
        );
        let decoded = decode(&encode(&structure)).unwrap();
        assert_eq!(decoded, structure);
        assert_eq!(decoded.entries()[20].fill_beat(), 21 * 32 + 28);
    }

    #[test]
    fn short_len_header_is_invalid() {
        let mut bytes = pssi(0, 1, &[], &[]);
        bytes[4..8].copy_from_slice(&0x1fu32.to_be_bytes());
        assert_eq!(
            err(&bytes),
            (AT + 4, "PSSI len_header", DecodeErrorKind::InvalidValue)
        );
    }

    #[test]
    fn an_entry_length_other_than_24_is_invalid() {
        let mut bytes = pssi(1, 1, &[], &entry(1, 1, 1));
        bytes[0x0c..0x10].copy_from_slice(&26u32.to_be_bytes());
        assert_eq!(
            err(&bytes),
            (
                AT + 0x0c,
                "PSSI len_entry_bytes",
                DecodeErrorKind::InvalidValue
            )
        );
    }

    #[test]
    fn count_past_the_entries_is_mismatch() {
        let body = [entry(1, 1, 1), entry(2, 33, 2), vec![0; 10]].concat();
        let bytes = pssi(3, 1, &[], &body);
        assert_eq!(
            err(&bytes),
            (
                AT + 0x10,
                "PSSI count",
                DecodeErrorKind::LengthMismatch {
                    declared: 3,
                    actual: 2,
                }
            )
        );
    }
}
