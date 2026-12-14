//! [`TrackAnalysis`]: a track's beat grid and cues in music terms (ADR-024).

use crate::anlz::{AnlzFile, Beat, CueSpan, HotCueSlot};

/// What a track's analysis file (`.DAT`) says about the music: its beat grid and cues. It
/// mirrors [`NewTrack`](crate::export::NewTrack)'s grid and cues.
///
/// More fields may come: cue names and colours (`.EXT` `PCO2`) and phrases (`PSSI`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackAnalysis {
    /// The beats, in file order; empty when the track has no grid.
    pub beat_grid: Vec<Beat>,
    /// The hot cues, in file order.
    pub hot_cues: Vec<HotCue>,
    /// The memory points and loops, in file order.
    pub memory_cues: Vec<MemoryCue>,
}

/// A hot cue: its slot and where it is. Names and colours may come.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HotCue {
    /// The slot, A to C on the CDJ-2000.
    pub slot: HotCueSlot,
    /// A point or a loop.
    pub span: CueSpan,
}

impl HotCue {
    /// The hot cue in `slot` at `span`.
    pub fn new(slot: HotCueSlot, span: CueSpan) -> Self {
        Self { slot, span }
    }
}

/// A memory point or loop. Names and colours may come.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MemoryCue {
    /// A point or a loop.
    pub span: CueSpan,
}

impl MemoryCue {
    /// The memory cue at `span`.
    pub fn new(span: CueSpan) -> Self {
        Self { span }
    }
}

impl TrackAnalysis {
    /// The music of a decoded `.DAT` file.
    pub(super) fn from_file(file: &AnlzFile) -> Self {
        Self {
            beat_grid: file
                .beat_grid()
                .map(|grid| grid.beats().to_vec())
                .unwrap_or_default(),
            hot_cues: file
                .hot_cues()
                .map(|list| {
                    let slotted =
                        |cue: &crate::anlz::Cue| Some(HotCue::new(cue.hot_cue()?, cue.span()));
                    list.cues().iter().filter_map(slotted).collect()
                })
                .unwrap_or_default(),
            memory_cues: file
                .memory_cues()
                .map(|list| {
                    let cues = list.cues().iter();
                    cues.map(|cue| MemoryCue::new(cue.span())).collect()
                })
                .unwrap_or_default(),
        }
    }
}
