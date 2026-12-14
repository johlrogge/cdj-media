//! [`TrackAnalysis`]: a track's beat grid, cues and phrases in music terms (ADR-024,
//! ADR-025).

use crate::anlz::{
    AnlzFile, Beat, Cue, CueList, CueSpan, ExtendedCue, HotCueSlot, PhraseEntry, SongStructure,
};

/// What a track's analysis files (`.DAT` and `.EXT`) say about the music: its beat grid,
/// cues and phrases. The grid and cues mirror [`NewTrack`](crate::export::NewTrack)'s.
///
/// The cues come from the `.EXT`'s `PCO2` lists when it has them, which add hot cues D to
/// H, names, colours and loop sizes; otherwise from the `.DAT`'s `PCOB` lists. Each kind
/// (hot or memory) is taken from `PCO2` on its own.
///
/// No cue is dropped: an entry of the hot-cue list without a slot (`hot_cue` 0, which
/// means memory) is a memory cue (ADR-024 amendment).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackAnalysis {
    /// The beats, in file order; empty when the track has no grid.
    pub beat_grid: Vec<Beat>,
    /// The hot cues, in file order.
    pub hot_cues: Vec<HotCue>,
    /// The memory points and loops: the memory list's entries in file order, then the
    /// hot-cue list's entries without a slot, in file order. The hot-cue list is the one
    /// [`hot_cues`](Self::hot_cues) come from.
    pub memory_cues: Vec<MemoryCue>,
    /// rekordbox's phrase analysis; `None` when the track has no `.EXT` or its `.EXT` has
    /// no `PSSI`.
    pub phrases: Option<Phrases>,
}

/// A hot cue: its slot, where it is, and its name, colour and loop size when the `.EXT`
/// gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HotCue {
    /// The slot: A to C in the `.DAT`, A to H in the `.EXT`.
    pub slot: HotCueSlot,
    /// A point or a loop.
    pub span: CueSpan,
    /// The cue's name (rekordbox's comment); `None` when it has none or it is empty.
    pub name: Option<String>,
    /// The cue's colour; `None` when it has none (see [`CueColor`]).
    pub color: Option<CueColor>,
    /// A loop's quantized size as `(numerator, denominator)` beats, e.g. `(1, 2)` for half
    /// a beat; `None` for points and for loops that are not quantized.
    pub loop_size: Option<(u16, u16)>,
}

impl HotCue {
    /// The hot cue in `slot` at `span`, without name, colour or loop size.
    pub fn new(slot: HotCueSlot, span: CueSpan) -> Self {
        Self {
            slot,
            span,
            name: None,
            color: None,
            loop_size: None,
        }
    }

    /// The same cue named `name`.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The same cue coloured `color`.
    #[must_use]
    pub fn with_color(mut self, color: CueColor) -> Self {
        self.color = Some(color);
        self
    }

    /// The same cue with the quantized loop size `numerator / denominator` beats.
    #[must_use]
    pub fn with_loop_size(mut self, numerator: u16, denominator: u16) -> Self {
        self.loop_size = Some((numerator, denominator));
        self
    }
}

/// A hot cue's colour, as the `.EXT` gives it.
///
/// A cue whose four colour bytes are all 0 has no colour: rekordbox's "no colour". Real
/// exports give hot cues A, B and C RGB `ff 00 17`, `00 c4 ff` and `33 ff 00` with `code` 0.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct CueColor {
    /// rekordbox's hot-cue palette index; 0 for the default.
    pub code: u8,
    /// The colour the player's LEDs show, as red, green and blue; `None` when all three
    /// are 0.
    pub rgb: Option<(u8, u8, u8)>,
}

impl CueColor {
    /// The colour of palette index `code` and `rgb`.
    pub fn new(code: u8, rgb: Option<(u8, u8, u8)>) -> Self {
        Self { code, rgb }
    }
}

/// A memory point or loop, and its name, colour and loop size when the `.EXT` gives them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryCue {
    /// A point or a loop.
    pub span: CueSpan,
    /// The cue's name (rekordbox's comment); `None` when it has none or it is empty.
    pub name: Option<String>,
    /// The cue's colour: a row of rekordbox's memory-cue colour table, from 1; `None` when
    /// it has no colour.
    pub color: Option<u8>,
    /// A loop's quantized size as `(numerator, denominator)` beats; `None` for points and
    /// for loops that are not quantized.
    pub loop_size: Option<(u16, u16)>,
}

impl MemoryCue {
    /// The memory cue at `span`, without name, colour or loop size.
    pub fn new(span: CueSpan) -> Self {
        Self {
            span,
            name: None,
            color: None,
            loop_size: None,
        }
    }

    /// The same cue named `name`.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The same cue in colour row `color`.
    #[must_use]
    pub fn with_color(mut self, color: u8) -> Self {
        self.color = Some(color);
        self
    }

    /// The same cue with the quantized loop size `numerator / denominator` beats.
    #[must_use]
    pub fn with_loop_size(mut self, numerator: u16, denominator: u16) -> Self {
        self.loop_size = Some((numerator, denominator));
        self
    }
}

/// rekordbox's phrase analysis of a track (`PSSI`, ADR-025).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Phrases {
    /// The track's mood, which decides the phrase names.
    pub mood: Mood,
    /// The lighting bank.
    pub bank: Bank,
    /// The beat where the last phrase ends.
    pub end_beat: u16,
    /// The phrases, in file order.
    pub phrases: Vec<Phrase>,
}

impl Phrases {
    /// Phrases of `mood` and `bank`, ending at `end_beat`.
    pub fn new(mood: Mood, bank: Bank, end_beat: u16, phrases: Vec<Phrase>) -> Self {
        Self {
            mood,
            bank,
            end_beat,
            phrases,
        }
    }
}

/// One phrase.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Phrase {
    /// The beat the phrase starts on, from 1.
    pub beat: u16,
    /// What the phrase is, named for the track's mood.
    pub kind: PhraseKind,
    /// The beat where the phrase's fill-in starts; `None` when it has none.
    pub fill_beat: Option<u16>,
}

impl Phrase {
    /// A phrase of `kind` from `beat`, with a fill-in from `fill_beat`.
    pub fn new(beat: u16, kind: PhraseKind, fill_beat: Option<u16>) -> Self {
        Self {
            beat,
            kind,
            fill_beat,
        }
    }
}

/// A track's mood (`PSSI` `mood`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mood {
    /// `mood` 1.
    High,
    /// `mood` 2.
    Mid,
    /// `mood` 3.
    Low,
    /// Any other `mood`; its phrases are all [`PhraseKind::Unknown`].
    Unknown(u16),
}

impl Mood {
    fn from_raw(raw: u16) -> Self {
        match raw {
            1 => Self::High,
            2 => Self::Mid,
            3 => Self::Low,
            other => Self::Unknown(other),
        }
    }
}

/// A track's lighting bank (`PSSI` `bank`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Bank {
    /// `bank` 0: rekordbox's default, which plays as Cool.
    Default,
    /// `bank` 1.
    Cool,
    /// `bank` 2.
    Natural,
    /// `bank` 3.
    Hot,
    /// `bank` 4.
    Subtle,
    /// `bank` 5.
    Warm,
    /// `bank` 6.
    Vivid,
    /// `bank` 7: Club 1.
    Club1,
    /// `bank` 8: Club 2.
    Club2,
    /// Any other `bank`.
    Unknown(u8),
}

impl Bank {
    fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::Default,
            1 => Self::Cool,
            2 => Self::Natural,
            3 => Self::Hot,
            4 => Self::Subtle,
            5 => Self::Warm,
            6 => Self::Vivid,
            7 => Self::Club1,
            8 => Self::Club2,
            other => Self::Unknown(other),
        }
    }
}

/// What a phrase is, named for the track's mood (ADR-025). The number is the variant,
/// e.g. `Verse(4)`; moods without variants of a phrase give it variant 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PhraseKind {
    /// Intro 1 or 2 (high mood); Intro (mid and low).
    Intro(u8),
    /// Up 1 to 3 (high mood only).
    Up(u8),
    /// Down (high mood only).
    Down,
    /// Chorus 1 or 2 (high mood); Chorus (mid and low).
    Chorus(u8),
    /// Outro 1 or 2 (high mood); Outro (mid and low).
    Outro(u8),
    /// Verse 1 to 6 (mid mood); Verse 1 or 2 (low mood).
    Verse(u8),
    /// Bridge (mid and low mood).
    Bridge,
    /// A raw `kind` the mood has no name for, or any `kind` of an unknown mood.
    Unknown(u16),
}

impl PhraseKind {
    /// Names `entry`'s raw `kind` for `mood`, per ADR-025's tables:
    /// - high: 1 Intro, 2 Up, 3 Down, 5 Chorus, 6 Outro. Intro, Chorus and Outro are
    ///   variant 1 when `k1` is 1, else 2. Up is variant 1 when `k2` and `k3` are 0, 2 when
    ///   only `k3` is set, and 3 when `k2` is set.
    /// - mid: 1 Intro, 2 to 7 Verse 1 to 6, 8 Bridge, 9 Chorus, 10 Outro.
    /// - low: 1 Intro, 2 to 4 Verse 1, 5 to 7 Verse 2, 8 Bridge, 9 Chorus, 10 Outro.
    fn resolve(mood: Mood, entry: &PhraseEntry) -> Self {
        let kind = entry.kind();
        let by_k1 = if entry.k1() == 1 { 1 } else { 2 };
        match (mood, kind) {
            (Mood::High, 1) => Self::Intro(by_k1),
            (Mood::High, 2) => Self::Up(match (entry.k2(), entry.k3()) {
                (0, 0) => 1,
                (0, _) => 2,
                _ => 3,
            }),
            (Mood::High, 3) => Self::Down,
            (Mood::High, 5) => Self::Chorus(by_k1),
            (Mood::High, 6) => Self::Outro(by_k1),
            (Mood::Mid | Mood::Low, 1) => Self::Intro(1),
            // Fits: 2 <= kind <= 7.
            (Mood::Mid, 2..=7) => Self::Verse(u8::try_from(kind - 1).unwrap_or(u8::MAX)),
            (Mood::Low, 2..=4) => Self::Verse(1),
            (Mood::Low, 5..=7) => Self::Verse(2),
            (Mood::Mid | Mood::Low, 8) => Self::Bridge,
            (Mood::Mid | Mood::Low, 9) => Self::Chorus(1),
            (Mood::Mid | Mood::Low, 10) => Self::Outro(1),
            _ => Self::Unknown(kind),
        }
    }
}

impl Phrases {
    /// The phrases of a `PSSI` tag. A phrase has a fill-in when its `fill` flag is set.
    fn from_structure(structure: &SongStructure) -> Self {
        let mood = Mood::from_raw(structure.mood());
        let phrase = |entry: &PhraseEntry| {
            let fill_beat = (entry.fill() != 0).then_some(entry.fill_beat());
            Phrase::new(entry.beat(), PhraseKind::resolve(mood, entry), fill_beat)
        };
        let phrases = structure.entries().iter().map(phrase).collect();
        Self::new(
            mood,
            Bank::from_raw(structure.bank()),
            structure.end_beat(),
            phrases,
        )
    }
}

impl TrackAnalysis {
    /// The music of a decoded `.DAT` file and, when the track has one, its `.EXT`.
    pub(super) fn from_files(dat: &AnlzFile, ext: Option<&AnlzFile>) -> Self {
        let (hot_cues, slotless): (Vec<HotCue>, Vec<MemoryCue>) =
            match ext.and_then(AnlzFile::extended_hot_cues) {
                Some(list) => {
                    let cues = list.cues().iter();
                    let slotless = cues.clone().filter(|cue| cue.hot_cue().is_none());
                    (
                        cues.filter_map(extended_hot_cue).collect(),
                        slotless.map(extended_memory_cue).collect(),
                    )
                }
                None => {
                    let cues = dat.hot_cues().map_or(&[][..], CueList::cues).iter();
                    let slotless = cues.clone().filter(|cue| cue.hot_cue().is_none());
                    let slotted = |cue: &Cue| Some(HotCue::new(cue.hot_cue()?, cue.span()));
                    (
                        cues.filter_map(slotted).collect(),
                        slotless.map(|cue| MemoryCue::new(cue.span())).collect(),
                    )
                }
            };
        let mut memory_cues: Vec<MemoryCue> = match ext.and_then(AnlzFile::extended_memory_cues) {
            Some(list) => list.cues().iter().map(extended_memory_cue).collect(),
            None => dat
                .memory_cues()
                .map(|list| {
                    let cues = list.cues().iter();
                    cues.map(|cue| MemoryCue::new(cue.span())).collect()
                })
                .unwrap_or_default(),
        };
        memory_cues.extend(slotless);
        Self {
            beat_grid: dat
                .beat_grid()
                .map(|grid| grid.beats().to_vec())
                .unwrap_or_default(),
            hot_cues,
            memory_cues,
            phrases: ext
                .and_then(AnlzFile::song_structure)
                .map(Phrases::from_structure),
        }
    }
}

/// The hot cue of a `PCO2` entry; `None` for an entry without a slot.
fn extended_hot_cue(cue: &ExtendedCue) -> Option<HotCue> {
    // No colour bytes, or all four 0: no colour.
    let color = match (cue.color_code(), cue.color_rgb()) {
        (Some(code), Some(rgb)) if (code, rgb) != (0, (0, 0, 0)) => {
            Some(CueColor::new(code, (rgb != (0, 0, 0)).then_some(rgb)))
        }
        _ => None,
    };
    Some(HotCue {
        slot: cue.hot_cue()?,
        span: cue.span(),
        name: name(cue),
        color,
        loop_size: loop_size(cue),
    })
}

/// The memory cue of a `PCO2` entry.
fn extended_memory_cue(cue: &ExtendedCue) -> MemoryCue {
    MemoryCue {
        span: cue.span(),
        name: name(cue),
        color: (cue.color_id() != 0).then_some(cue.color_id()),
        loop_size: loop_size(cue),
    }
}

/// The entry's comment, unless it is missing or empty.
fn name(cue: &ExtendedCue) -> Option<String> {
    cue.comment()
        .filter(|comment| !comment.is_empty())
        .map(str::to_owned)
}

/// A loop's quantized size; `None` for points and when either part is 0.
fn loop_size(cue: &ExtendedCue) -> Option<(u16, u16)> {
    let size = (cue.loop_numerator(), cue.loop_denominator());
    let quantized = matches!(cue.span(), CueSpan::Loop { .. }) && size.0 != 0 && size.1 != 0;
    quantized.then_some(size)
}
