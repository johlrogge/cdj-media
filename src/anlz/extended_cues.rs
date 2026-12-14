//! `PCO2`: an extended list of hot cues or memory points, each a nested `PCP2` entry, in
//! `.EXT` files (ADR-025). It holds the same cues as `PCOB` plus hot cues D to H, comments,
//! colours and quantized loop sizes.
//!
//! Offsets are from the start of the tag or entry; all integers are big-endian.
//!
//! `PCO2`:
//!
//! | bytes              | field      | meaning                                          |
//! |--------------------|------------|--------------------------------------------------|
//! | 0..12              | common     | `PCO2`, `len_header` (0x14 or more), `len_tag`   |
//! | 0x0c..0x10         | `type`     | 0: memory points, 1: hot cues                    |
//! | 0x10..0x12         | `count`    | number of `PCP2` entries                         |
//! | 0x12..0x14         | `unknown1` | not understood; 0 in real files                  |
//! | 0x14..`len_header` | header tail| not documented; kept verbatim                    |
//! | `len_header`..     | cues       | `count` `PCP2` entries, then a body tail         |
//!
//! `PCP2`, framed like a tag. The documented offsets assume `len_header` is 0x10; the body
//! fields are read from `len_header` on, after any header tail.
//!
//! | bytes          | field              | meaning                                        |
//! |----------------|--------------------|------------------------------------------------|
//! | 0..12          | common             | `PCP2`, `len_header` (0x10 or more), `len_entry` |
//! | 0x0c..0x10     | `hot_cue`          | 0: memory point, 1: A … 8: H                   |
//! | 0x10           | `type`             | 1: point, 2: loop                              |
//! | 0x11..0x14     | `unknown1`         | not understood; `00 03 e8` per djl-analysis    |
//! | 0x14..0x18     | `time`             | position in milliseconds                       |
//! | 0x18..0x1c     | `loop_time`        | loop end in milliseconds                       |
//! | 0x1c           | `color_id`         | memory and loop colour: 0 none, else a row     |
//! | 0x1d..0x24     | `unknown2`         | not understood; `01` then zeros                |
//! | 0x24..0x26     | `loop_numerator`   | quantized loop size; 0 when unquantized        |
//! | 0x26..0x28     | `loop_denominator` | quantized loop size; 0 when unquantized        |
//! | 0x28..0x2c     | `len_comment`      | comment length in bytes; 0 for none            |
//! | 0x2c..         | comment            | UTF-16BE ending in a two-byte NUL              |
//! | then 1         | `color_code`       | hot-cue palette index; 0 for the default       |
//! | then 3         | red, green, blue   | hot-cue colour                                 |
//! | rest           | body tail          | not documented; kept verbatim                  |
//!
//! Short entries are valid: an entry that ends before `len_comment` has no comment and no
//! colour, and one that ends before the four colour bytes has no colour. Fewer than four
//! bytes where `len_comment` or the colour would be are kept as the body tail.

use super::FourCc;
use super::cues::{CueListKind, CueSpan, HotCueSlot};
use super::tag::{Frame, read_frame, write_frame};
use crate::bytes::{Reader, Writer};
use crate::encoding::{Millis, utf16};
use crate::error::{DecodeContext, DecodeError, DecodeErrorKind, EncodeError};

/// Documented `len_header` of a `PCO2` tag.
const LEN_HEADER: u32 = 0x14;

/// Code of a cue entry nested in a `PCO2` tag.
const PCP2: FourCc = FourCc::new(*b"PCP2");

/// Documented `len_header` of a `PCP2` entry.
const PCP2_LEN_HEADER: u32 = 0x10;

/// `PCP2` `unknown1` as djl-analysis documents it and the fixtures hold it (ADR-025).
const PCP2_UNKNOWN1: [u8; 3] = [0x00, 0x03, 0xe8];

/// `PCP2` `unknown2` as djl-analysis documents it (ADR-025): `01` then zeros.
const PCP2_UNKNOWN2: [u8; 7] = [1, 0, 0, 0, 0, 0, 0];

/// The comment field of a [`ExtendedCue`], kept so that every entry round-trips.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Comment {
    /// The entry ends before `len_comment`.
    Absent,
    /// `len_comment` is 0.
    Empty,
    /// `len_comment` bytes of UTF-16BE text ending in a NUL, which is not kept.
    Text(String),
}

/// One cue: a `PCP2` entry of an [`ExtendedCues`] list.
///
/// The `hot_cue`, `type`, `time` and `loop_time` fields are stored as read, like
/// [`Cue`](super::Cue)'s, so every entry round-trips; [`ExtendedCue::hot_cue`] and
/// [`ExtendedCue::span`] interpret them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExtendedCue {
    hot_cue: u32,
    cue_type: u8,
    unknown1: [u8; 3],
    time: u32,
    loop_time: u32,
    color_id: u8,
    unknown2: [u8; 7],
    loop_numerator: u16,
    loop_denominator: u16,
    comment: Comment,
    color: Option<[u8; 4]>,
    header_tail: Vec<u8>,
    body_tail: Vec<u8>,
}

impl ExtendedCue {
    /// A memory point or loop (`hot_cue` 0) with the reference's unknown values, no comment
    /// and no colour: a 44-byte entry.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn memory(span: CueSpan) -> Self {
        Self::with_raw_slot(0, span)
    }

    /// A hot cue in `slot`, otherwise like [`ExtendedCue::memory`].
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn hot(slot: HotCueSlot, span: CueSpan) -> Self {
        Self::with_raw_slot(slot.to_u32(), span)
    }

    fn with_raw_slot(hot_cue: u32, span: CueSpan) -> Self {
        let (cue_type, time, loop_time) = match span {
            CueSpan::Point(time) => (1, time.get(), 0),
            CueSpan::Loop { start, end } => (2, start.get(), end.get()),
            CueSpan::Other {
                cue_type,
                time,
                loop_time,
            } => (cue_type, time, loop_time),
        };
        Self {
            hot_cue,
            cue_type,
            unknown1: PCP2_UNKNOWN1,
            time,
            loop_time,
            color_id: 0,
            unknown2: PCP2_UNKNOWN2,
            loop_numerator: 0,
            loop_denominator: 0,
            comment: Comment::Empty,
            color: None,
            header_tail: Vec::new(),
            body_tail: Vec::new(),
        }
    }

    /// Replaces the comment; an entry without one gets `len_comment`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_comment(mut self, comment: impl Into<String>) -> Self {
        self.comment = Comment::Text(comment.into());
        self
    }

    /// Replaces the memory and loop colour `color_id`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_color_id(mut self, color_id: u8) -> Self {
        self.color_id = color_id;
        self
    }

    /// Sets the hot-cue colour bytes: `color_code`, red, green, blue. An entry without a
    /// comment gets `len_comment` 0.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_color(mut self, code: u8, rgb: (u8, u8, u8)) -> Self {
        if self.comment == Comment::Absent {
            self.comment = Comment::Empty;
        }
        self.color = Some([code, rgb.0, rgb.1, rgb.2]);
        self
    }

    /// Replaces the quantized loop size.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn with_loop_size(mut self, numerator: u16, denominator: u16) -> Self {
        self.loop_numerator = numerator;
        self.loop_denominator = denominator;
        self
    }

    /// Replaces `unknown1` and `unknown2`.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_unknowns(mut self, unknown1: [u8; 3], unknown2: [u8; 7]) -> Self {
        self.unknown1 = unknown1;
        self.unknown2 = unknown2;
        self
    }

    /// Replaces the entry header bytes after the documented header (`0x10..len_header`).
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_header_tail(mut self, header_tail: Vec<u8>) -> Self {
        self.header_tail = header_tail;
        self
    }

    /// Ends the entry before `len_comment`, dropping the comment and the colour, and keeps
    /// `tail` (fewer than four bytes, or it would read back as `len_comment`) after it.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn without_comment_field(mut self, tail: Vec<u8>) -> Self {
        self.comment = Comment::Absent;
        self.color = None;
        self.body_tail = tail;
        self
    }

    /// Replaces the bytes after the colour, or after the comment when there is no colour
    /// (then fewer than four, or they would read back as a colour).
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_body_tail(mut self, body_tail: Vec<u8>) -> Self {
        self.body_tail = body_tail;
        self
    }

    /// The hot cue slot, or `None` for a memory point (`hot_cue` 0).
    pub fn hot_cue(&self) -> Option<HotCueSlot> {
        HotCueSlot::from_u32(self.hot_cue)
    }

    /// The raw `hot_cue` field (offset 0x0c).
    pub fn raw_hot_cue(&self) -> u32 {
        self.hot_cue
    }

    /// Where the cue is, interpreted from the `type`, `time` and `loop_time` fields as for
    /// [`Cue::span`](super::Cue::span).
    pub fn span(&self) -> CueSpan {
        match self.cue_type {
            1 => CueSpan::Point(Millis::new(self.time)),
            2 => CueSpan::Loop {
                start: Millis::new(self.time),
                end: Millis::new(self.loop_time),
            },
            cue_type => CueSpan::Other {
                cue_type,
                time: self.time,
                loop_time: self.loop_time,
            },
        }
    }

    /// The raw `type` byte (offset 0x10): 1 for a point, 2 for a loop.
    pub fn cue_type(&self) -> u8 {
        self.cue_type
    }

    /// The raw `loop_time` field (offset 0x18), also for points.
    pub fn raw_loop_time(&self) -> u32 {
        self.loop_time
    }

    /// The memory and loop colour `color_id` (offset 0x1c): 0 for none, else a row of
    /// rekordbox's colour table.
    pub fn color_id(&self) -> u8 {
        self.color_id
    }

    /// The quantized loop size's numerator (offset 0x24); 0 when unquantized.
    pub fn loop_numerator(&self) -> u16 {
        self.loop_numerator
    }

    /// The quantized loop size's denominator (offset 0x26); 0 when unquantized.
    pub fn loop_denominator(&self) -> u16 {
        self.loop_denominator
    }

    /// The comment, without its NUL; `None` when the entry has no comment field or
    /// `len_comment` is 0. A comment of only the NUL is `Some("")`.
    pub fn comment(&self) -> Option<&str> {
        match &self.comment {
            Comment::Text(text) => Some(text),
            Comment::Absent | Comment::Empty => None,
        }
    }

    /// Whether the entry has the `len_comment` field: `false` for an entry that ends before
    /// it.
    pub fn has_comment_field(&self) -> bool {
        self.comment != Comment::Absent
    }

    /// The hot-cue palette index `color_code`; `None` when the entry ends before the colour.
    pub fn color_code(&self) -> Option<u8> {
        self.color.map(|[code, ..]| code)
    }

    /// The hot-cue colour as red, green and blue; `None` when the entry ends before the
    /// colour.
    pub fn color_rgb(&self) -> Option<(u8, u8, u8)> {
        self.color.map(|[_, r, g, b]| (r, g, b))
    }

    /// `unknown1` (offsets 0x11 to 0x13), not understood.
    pub fn unknown1(&self) -> [u8; 3] {
        self.unknown1
    }

    /// `unknown2` (offsets 0x1d to 0x23), not understood.
    pub fn unknown2(&self) -> [u8; 7] {
        self.unknown2
    }

    /// Entry header bytes after the documented header (`0x10..len_header`); empty when built.
    pub fn header_tail(&self) -> &[u8] {
        &self.header_tail
    }

    /// Entry bytes after the colour, or after the last field the entry has; empty when built.
    pub fn body_tail(&self) -> &[u8] {
        &self.body_tail
    }

    fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let frame = read_frame(r)?;
        frame.expect_fourcc(PCP2, "PCP2 fourcc")?;
        frame.require_len_header(PCP2_LEN_HEADER, "PCP2 len_header")?;
        let Frame {
            mut header,
            mut body,
            ..
        } = frame;
        let hot_cue = header.u32_be().context("PCP2 hot_cue")?;
        let header_tail = header.take_rest().to_vec();

        let cue_type = body.u8().context("PCP2 type")?;
        let unknown1 = body.array().context("PCP2 unknown1")?;
        let time = body.u32_be().context("PCP2 time")?;
        let loop_time = body.u32_be().context("PCP2 loop_time")?;
        let color_id = body.u8().context("PCP2 color_id")?;
        let unknown2 = body.array().context("PCP2 unknown2")?;
        let loop_numerator = body.u16_be().context("PCP2 loop_numerator")?;
        let loop_denominator = body.u16_be().context("PCP2 loop_denominator")?;
        let (comment, color) = if body.remaining() < 4 {
            (Comment::Absent, None)
        } else {
            let comment = decode_comment(&mut body)?;
            let color = if body.remaining() < 4 {
                None
            } else {
                Some(body.array().context("PCP2 color")?)
            };
            (comment, color)
        };
        let body_tail = body.take_rest().to_vec();
        Ok(Self {
            hot_cue,
            cue_type,
            unknown1,
            time,
            loop_time,
            color_id,
            unknown2,
            loop_numerator,
            loop_denominator,
            comment,
            color,
            header_tail,
            body_tail,
        })
    }

    fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        write_frame(
            w,
            PCP2,
            |w| {
                w.u32_be(self.hot_cue);
                w.bytes(&self.header_tail);
                Ok(())
            },
            |w| {
                w.u8(self.cue_type);
                w.bytes(&self.unknown1);
                w.u32_be(self.time);
                w.u32_be(self.loop_time);
                w.u8(self.color_id);
                w.bytes(&self.unknown2);
                w.u16_be(self.loop_numerator);
                w.u16_be(self.loop_denominator);
                match &self.comment {
                    Comment::Absent => {}
                    Comment::Empty => w.u32_be(0),
                    Comment::Text(text) => {
                        let len = u32::try_from(utf16::encoded_len(text)).map_err(|_| {
                            EncodeError::LengthOverflow {
                                context: "PCP2 len_comment",
                            }
                        })?;
                        w.u32_be(len);
                        utf16::encode_nul_terminated(w, text);
                    }
                }
                if let Some(color) = self.color {
                    w.bytes(&color);
                }
                w.bytes(&self.body_tail);
                Ok(())
            },
        )
    }
}

/// Reads `len_comment` and the comment after it.
///
/// # Errors
///
/// [`DecodeErrorKind::LengthMismatch`] at `len_comment` when it runs past the entry, and
/// [`DecodeErrorKind::InvalidValue`] where the comment is not UTF-16BE ending in a NUL.
fn decode_comment(body: &mut Reader<'_>) -> Result<Comment, DecodeError> {
    let len_at = body.position();
    let len = body.u32_be().context("PCP2 len_comment")?;
    if len == 0 {
        return Ok(Comment::Empty);
    }
    let available = u64::try_from(body.remaining()).unwrap_or(u64::MAX);
    if u64::from(len) > available {
        return Err(DecodeError::new(
            len_at,
            "PCP2 len_comment",
            DecodeErrorKind::LengthMismatch {
                declared: u64::from(len),
                actual: available,
            },
        ));
    }
    // Fits: len <= remaining, which is a usize.
    let len = usize::try_from(len).unwrap_or(usize::MAX);
    let mut text = body.sub_reader(len).context("PCP2 comment")?;
    utf16::decode_nul_terminated(&mut text, "PCP2 comment").map(Comment::Text)
}

/// The `PCO2` tag: an extended list of hot cues or of memory points (ADR-025).
///
/// `.EXT` files have two: hot cues, then memory points. Select them with
/// [`AnlzFile::extended_hot_cues`](super::AnlzFile::extended_hot_cues) and
/// [`AnlzFile::extended_memory_cues`](super::AnlzFile::extended_memory_cues), which go by
/// [`CueListKind`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExtendedCues {
    list_type: u32,
    unknown1: u16,
    header_tail: Vec<u8>,
    cues: Vec<ExtendedCue>,
    body_tail: Vec<u8>,
}

impl ExtendedCues {
    /// A list of `kind` holding `cues` as given.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "crate-private until writing PCO2 is in scope (ADR-025)"
        )
    )]
    pub(crate) fn new(kind: CueListKind, cues: Vec<ExtendedCue>) -> Self {
        Self {
            list_type: kind.to_u32(),
            unknown1: 0,
            header_tail: Vec::new(),
            cues,
            body_tail: Vec::new(),
        }
    }

    /// Replaces `unknown1` (offset 0x12).
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_unknown1(mut self, unknown1: u16) -> Self {
        self.unknown1 = unknown1;
        self
    }

    /// Replaces the header bytes after the documented header (`0x14..len_header`).
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_header_tail(mut self, header_tail: Vec<u8>) -> Self {
        self.header_tail = header_tail;
        self
    }

    /// Replaces the body bytes after the last cue.
    #[must_use]
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "crate-private until a caller needs it (ADR-004)")
    )]
    pub(crate) fn with_body_tail(mut self, body_tail: Vec<u8>) -> Self {
        self.body_tail = body_tail;
        self
    }

    /// Whether the list holds hot cues or memory points, interpreted from `type`.
    pub fn kind(&self) -> CueListKind {
        CueListKind::from_u32(self.list_type)
    }

    /// The raw `type` field (offset 0x0c).
    pub fn raw_type(&self) -> u32 {
        self.list_type
    }

    /// The cues, in file order.
    pub fn cues(&self) -> &[ExtendedCue] {
        &self.cues
    }

    /// `unknown1` (offset 0x12), not understood.
    pub fn unknown1(&self) -> u16 {
        self.unknown1
    }

    /// Header bytes after the documented header (`0x14..len_header`); empty when built.
    pub fn header_tail(&self) -> &[u8] {
        &self.header_tail
    }

    /// Body bytes after the last cue; empty when built.
    pub fn body_tail(&self) -> &[u8] {
        &self.body_tail
    }

    pub(crate) fn decode(frame: Frame<'_>) -> Result<Self, DecodeError> {
        frame.require_len_header(LEN_HEADER, "PCO2 len_header")?;
        let Frame {
            mut header,
            mut body,
            ..
        } = frame;
        let list_type = header.u32_be().context("PCO2 type")?;
        let count_at = header.position();
        let count = header.u16_be().context("PCO2 count")?;
        let unknown1 = header.u16_be().context("PCO2 unknown1")?;
        let header_tail = header.take_rest().to_vec();

        let mut cues = Vec::new();
        for parsed in 0..count {
            if body.remaining() == 0 {
                return Err(DecodeError::new(
                    count_at,
                    "PCO2 count",
                    DecodeErrorKind::LengthMismatch {
                        declared: u64::from(count),
                        actual: u64::from(parsed),
                    },
                ));
            }
            cues.push(ExtendedCue::decode(&mut body)?);
        }
        let body_tail = body.take_rest().to_vec();
        Ok(Self {
            list_type,
            unknown1,
            header_tail,
            cues,
            body_tail,
        })
    }

    pub(crate) fn encode(&self, w: &mut Writer) -> Result<(), EncodeError> {
        let count = u16::try_from(self.cues.len()).map_err(|_| EncodeError::LengthOverflow {
            context: "PCO2 count",
        })?;
        write_frame(
            w,
            FourCc::PCO2,
            |w| {
                w.u32_be(self.list_type);
                w.u16_be(count);
                w.u16_be(self.unknown1);
                w.bytes(&self.header_tail);
                Ok(())
            },
            |w| {
                for cue in &self.cues {
                    cue.encode(w)?;
                }
                w.bytes(&self.body_tail);
                Ok(())
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tag starts at this offset in every test, so offsets are absolute.
    const AT: u64 = 0x40;

    /// Offset of the first entry: the tag's `len_header`.
    const FIRST: u64 = AT + 0x14;

    fn ms(ms: u32) -> Millis {
        Millis::new(ms)
    }

    /// The fields of a hand-built `PCP2` entry up to the loop size (entry offsets 0x0c to
    /// 0x28), with made-up unknowns so the test proves they are kept.
    struct Fixed {
        hot_cue: u32,
        cue_type: u8,
        time: u32,
        loop_time: u32,
        color_id: u8,
        loop_size: (u16, u16),
    }

    impl Fixed {
        fn point(hot_cue: u32, time: u32) -> Self {
            Self {
                hot_cue,
                cue_type: 1,
                time,
                loop_time: 0xffff_ffff,
                color_id: 0,
                loop_size: (0, 0),
            }
        }

        /// The 28 bytes from `hot_cue` to `loop_denominator`.
        fn bytes(&self) -> Vec<u8> {
            let mut out = self.hot_cue.to_be_bytes().to_vec();
            out.push(self.cue_type);
            out.extend_from_slice(&[0xa1, 0xa2, 0xa3]);
            out.extend_from_slice(&self.time.to_be_bytes());
            out.extend_from_slice(&self.loop_time.to_be_bytes());
            out.push(self.color_id);
            out.extend_from_slice(&[0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7]);
            out.extend_from_slice(&self.loop_size.0.to_be_bytes());
            out.extend_from_slice(&self.loop_size.1.to_be_bytes());
            out
        }
    }

    /// `len_comment` and the UTF-16BE comment with its NUL.
    fn comment(text: &str) -> Vec<u8> {
        let mut units: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        units.extend_from_slice(&[0, 0]);
        let mut out = (units.len() as u32).to_be_bytes().to_vec();
        out.extend(units);
        out
    }

    /// A `PCP2` entry by hand: `len_header` 0x10, `fixed`, then `rest`.
    fn pcp2(fixed: &Fixed, rest: &[u8]) -> Vec<u8> {
        let fixed = fixed.bytes();
        let len_entry = 12 + fixed.len() as u32 + rest.len() as u32;
        let mut out = b"PCP2".to_vec();
        out.extend_from_slice(&0x10u32.to_be_bytes());
        out.extend_from_slice(&len_entry.to_be_bytes());
        out.extend(fixed);
        out.extend_from_slice(rest);
        out
    }

    /// A `PCO2` tag by hand: `len_header` 0x14, `unknown1` 0, then `body`.
    fn pco2(kind: u32, count: u16, body: &[u8]) -> Vec<u8> {
        let mut out = b"PCO2".to_vec();
        out.extend_from_slice(&0x14u32.to_be_bytes());
        out.extend_from_slice(&(0x14 + body.len() as u32).to_be_bytes());
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn decode(bytes: &[u8]) -> Result<ExtendedCues, DecodeError> {
        let mut padded = vec![0xee; AT as usize];
        padded.extend_from_slice(bytes);
        let mut r = Reader::new(&padded);
        r.bytes(AT as usize).unwrap();
        ExtendedCues::decode(read_frame(&mut r)?)
    }

    fn encode(list: &ExtendedCues) -> Vec<u8> {
        let mut w = Writer::new();
        list.encode(&mut w).unwrap();
        w.into_inner()
    }

    fn err(bytes: &[u8]) -> (u64, &'static str, DecodeErrorKind) {
        let e = decode(bytes).unwrap_err();
        (e.offset, e.context, e.kind)
    }

    /// Decodes a one-entry list, checks it round-trips, and returns the entry.
    fn single(kind: u32, entry: &[u8]) -> ExtendedCue {
        let bytes = pco2(kind, 1, entry);
        let list = decode(&bytes).unwrap();
        assert_eq!(encode(&list), bytes, "round trip");
        let [cue] = list.cues() else {
            panic!("one cue expected");
        };
        cue.clone()
    }

    #[test]
    fn named_memory_cue_with_non_ascii_comment_decodes_and_round_trips() {
        let fixed = Fixed {
            color_id: 3,
            ..Fixed::point(0, 12_345)
        };
        let name = "Drop – Björk \u{1f3b5}";
        let rest = [comment(name), vec![0, 0, 0, 0], vec![0xc1; 3]].concat();
        let bytes = pco2(0, 1, &pcp2(&fixed, &rest));
        let list = decode(&bytes).unwrap();
        assert_eq!(list.kind(), CueListKind::Memory);
        assert_eq!(list.raw_type(), 0);
        assert_eq!(list.unknown1(), 0);
        let [cue] = list.cues() else {
            panic!("one cue expected");
        };
        assert_eq!(cue.hot_cue(), None);
        assert_eq!(cue.raw_hot_cue(), 0);
        assert_eq!(cue.span(), CueSpan::Point(ms(12_345)));
        assert_eq!(cue.cue_type(), 1);
        assert_eq!(cue.raw_loop_time(), 0xffff_ffff);
        assert_eq!(cue.color_id(), 3);
        assert_eq!(cue.comment(), Some(name));
        assert!(cue.has_comment_field());
        assert_eq!(cue.color_code(), Some(0));
        assert_eq!(cue.color_rgb(), Some((0, 0, 0)));
        assert_eq!(cue.unknown1(), [0xa1, 0xa2, 0xa3]);
        assert_eq!(cue.unknown2(), [0xb1, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7]);
        assert_eq!(cue.body_tail(), [0xc1; 3]);
        assert_eq!(cue.header_tail(), [0u8; 0]);
        assert_eq!((cue.loop_numerator(), cue.loop_denominator()), (0, 0));
        assert_eq!(encode(&list), bytes);
    }

    #[test]
    fn loop_with_a_quantized_size_decodes_and_round_trips() {
        let fixed = Fixed {
            cue_type: 2,
            time: 1_000,
            loop_time: 3_000,
            loop_size: (4, 1),
            ..Fixed::point(0, 0)
        };
        let cue = single(0, &pcp2(&fixed, &[comment(""), vec![0; 4]].concat()));
        assert_eq!(
            cue.span(),
            CueSpan::Loop {
                start: ms(1_000),
                end: ms(3_000),
            }
        );
        assert_eq!((cue.loop_numerator(), cue.loop_denominator()), (4, 1));
        // A comment of only the NUL is an empty comment, told apart from `len_comment` 0.
        assert_eq!(cue.comment(), Some(""));
    }

    #[test]
    fn hot_cue_e_with_a_colour_decodes_and_round_trips() {
        let rest = [vec![0, 0, 0, 0], vec![0x2a, 0xff, 0x00, 0x17]].concat();
        let cue = single(1, &pcp2(&Fixed::point(5, 42), &rest));
        assert_eq!(cue.hot_cue(), Some(HotCueSlot::E));
        assert_eq!(cue.raw_hot_cue(), 5);
        assert_eq!(cue.comment(), None);
        assert!(cue.has_comment_field());
        assert_eq!(cue.color_code(), Some(0x2a));
        assert_eq!(cue.color_rgb(), Some((0xff, 0x00, 0x17)));
        assert_eq!(cue.body_tail(), [0u8; 0]);
    }

    #[test]
    fn an_entry_ending_before_the_comment_has_no_comment_and_no_colour() {
        // Ends right after the loop size, at 0x28.
        let cue = single(1, &pcp2(&Fixed::point(1, 7), &[]));
        assert_eq!(cue.comment(), None);
        assert!(!cue.has_comment_field());
        assert_eq!(cue.color_code(), None);
        assert_eq!(cue.color_rgb(), None);
        // Fewer than four bytes where `len_comment` would be are the body tail.
        let cue = single(1, &pcp2(&Fixed::point(1, 7), &[9, 8, 7]));
        assert!(!cue.has_comment_field());
        assert_eq!(cue.body_tail(), [9, 8, 7]);
        // `len_comment` 0 and nothing else: the 44-byte entry of real-stick.
        let cue = single(1, &pcp2(&Fixed::point(1, 7), &[0, 0, 0, 0]));
        assert!(cue.has_comment_field());
        assert_eq!((cue.comment(), cue.color_code()), (None, None));
    }

    #[test]
    fn an_entry_ending_before_the_colour_has_no_colour() {
        let cue = single(1, &pcp2(&Fixed::point(2, 7), &comment("A")));
        assert_eq!(cue.comment(), Some("A"));
        assert_eq!((cue.color_code(), cue.color_rgb()), (None, None));
        let rest = [comment("A"), vec![1, 2]].concat();
        let cue = single(1, &pcp2(&Fixed::point(2, 7), &rest));
        assert_eq!(cue.color_code(), None);
        assert_eq!(cue.body_tail(), [1, 2]);
    }

    #[test]
    fn several_entries_and_tails_round_trip() {
        let mut first = pcp2(&Fixed::point(1, 1), &[0, 0, 0, 0, 1, 2, 3, 4]);
        // Grow the first entry's header by 2 bytes.
        first[4..8].copy_from_slice(&0x12u32.to_be_bytes());
        let len_entry = first.len() as u32 + 2;
        first[8..12].copy_from_slice(&len_entry.to_be_bytes());
        first.splice(0x10..0x10, [0xd1, 0xd2]);
        let second = pcp2(&Fixed::point(8, 2), &[]);
        let body = [first, second, vec![0xe1]].concat();
        let mut bytes = pco2(1, 2, &body);
        bytes[4..8].copy_from_slice(&0x15u32.to_be_bytes());
        bytes.insert(0x14, 0xf1);
        let len_tag = bytes.len() as u32;
        bytes[8..12].copy_from_slice(&len_tag.to_be_bytes());

        let list = decode(&bytes).unwrap();
        assert_eq!(list.header_tail(), [0xf1]);
        assert_eq!(list.body_tail(), [0xe1]);
        assert_eq!(list.cues().len(), 2);
        assert_eq!(list.cues()[0].header_tail(), [0xd1, 0xd2]);
        assert_eq!(list.cues()[0].color_rgb(), Some((2, 3, 4)));
        assert_eq!(list.cues()[1].raw_hot_cue(), 8);
        assert_eq!(encode(&list), bytes);
    }

    #[test]
    fn len_comment_past_the_entry_is_mismatch_at_len_comment() {
        let rest = [10u32.to_be_bytes().to_vec(), vec![0, b'a', 0, 0]].concat();
        let bytes = pco2(1, 1, &pcp2(&Fixed::point(1, 0), &rest));
        assert_eq!(
            err(&bytes),
            (
                FIRST + 0x28,
                "PCP2 len_comment",
                DecodeErrorKind::LengthMismatch {
                    declared: 10,
                    actual: 4,
                }
            )
        );
    }

    #[test]
    fn a_comment_without_its_nul_is_invalid() {
        let rest = [4u32.to_be_bytes().to_vec(), vec![0, b'a', 0, b'b']].concat();
        let bytes = pco2(1, 1, &pcp2(&Fixed::point(1, 0), &rest));
        assert_eq!(
            err(&bytes),
            (FIRST + 0x2e, "PCP2 comment", DecodeErrorKind::InvalidValue)
        );
    }

    #[test]
    fn count_past_the_entries_is_mismatch() {
        let bytes = pco2(1, 3, &pcp2(&Fixed::point(1, 0), &[]));
        assert_eq!(
            err(&bytes),
            (
                AT + 0x10,
                "PCO2 count",
                DecodeErrorKind::LengthMismatch {
                    declared: 3,
                    actual: 1,
                }
            )
        );
    }

    #[test]
    fn an_entry_too_short_for_its_fields_is_unexpected_eof_at_the_field() {
        let mut entry = pcp2(&Fixed::point(1, 0), &[]);
        entry.truncate(0x26);
        entry[8..12].copy_from_slice(&0x26u32.to_be_bytes());
        let bytes = pco2(1, 1, &entry);
        assert_eq!(
            err(&bytes),
            (
                FIRST + 0x26,
                "PCP2 loop_denominator",
                DecodeErrorKind::UnexpectedEof {
                    needed: 2,
                    available: 0,
                }
            )
        );
    }

    #[test]
    fn short_len_headers_and_other_entries_are_errors() {
        let mut bytes = pco2(1, 0, &[]);
        bytes[4..8].copy_from_slice(&0x13u32.to_be_bytes());
        assert_eq!(
            err(&bytes),
            (AT + 4, "PCO2 len_header", DecodeErrorKind::InvalidValue)
        );
        let mut entry = pcp2(&Fixed::point(1, 0), &[]);
        entry[4..8].copy_from_slice(&0x0fu32.to_be_bytes());
        assert_eq!(
            err(&pco2(1, 1, &entry)),
            (FIRST + 4, "PCP2 len_header", DecodeErrorKind::InvalidValue)
        );
        let mut entry = pcp2(&Fixed::point(1, 0), &[]);
        entry[..4].copy_from_slice(b"PCPT");
        assert_eq!(
            err(&pco2(1, 1, &entry)),
            (
                FIRST,
                "PCP2 fourcc",
                DecodeErrorKind::BadMagic {
                    expected: *b"PCP2",
                    found: *b"PCPT",
                }
            )
        );
    }

    #[test]
    fn built_entries_round_trip() {
        let looped = CueSpan::Loop {
            start: ms(1),
            end: ms(2),
        };
        let list = ExtendedCues::new(
            CueListKind::Hot,
            vec![
                ExtendedCue::hot(HotCueSlot::A, CueSpan::Point(ms(5)))
                    .with_comment("Intro")
                    .with_color(1, (0x30, 0x5a, 0xff)),
                ExtendedCue::hot(HotCueSlot::H, looped).with_loop_size(1, 2),
                ExtendedCue::memory(CueSpan::Point(ms(9))).with_color_id(4),
                ExtendedCue::memory(CueSpan::Point(ms(9))).without_comment_field(vec![1]),
            ],
        );
        let decoded = decode(&encode(&list)).unwrap();
        assert_eq!(decoded, list);
        let cues = decoded.cues();
        assert_eq!(cues[0].comment(), Some("Intro"));
        assert_eq!(cues[0].color_rgb(), Some((0x30, 0x5a, 0xff)));
        assert_eq!(cues[1].span(), looped);
        assert_eq!(cues[1].hot_cue(), Some(HotCueSlot::H));
        assert_eq!(cues[2].color_id(), 4);
        assert_eq!(cues[2].unknown1(), [0, 3, 0xe8]);
        assert_eq!(cues[2].unknown2(), [1, 0, 0, 0, 0, 0, 0]);
        assert!(!cues[3].has_comment_field());
    }
}
