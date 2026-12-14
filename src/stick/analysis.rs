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
    /// The hot cues and their slots, in file order.
    pub hot_cues: Vec<(HotCueSlot, CueSpan)>,
    /// The memory points and loops, in file order.
    pub memory_cues: Vec<CueSpan>,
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
                    let slotted = |cue: &crate::anlz::Cue| Some((cue.hot_cue()?, cue.span()));
                    list.cues().iter().filter_map(slotted).collect()
                })
                .unwrap_or_default(),
            memory_cues: file
                .memory_cues()
                .map(|list| list.cues().iter().map(crate::anlz::Cue::span).collect())
                .unwrap_or_default(),
        }
    }
}
