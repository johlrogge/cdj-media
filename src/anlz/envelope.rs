//! [`Envelope`]: a caller's waveform envelope, and its mapping onto `PWV3`, `PWAV` and
//! `PWV2` (ADR-021).

use std::ops::Range;

use super::defaults;
use super::waveform::{MAX_HEIGHT, MAX_TINY_HEIGHT};
use super::{
    PREVIEW_COLUMNS, TINY_PREVIEW_COLUMNS, TinyWaveformPreview, WaveformDetail, WaveformPreview,
};
use crate::error::EncodeError;

/// A track's waveform envelope: 150 entries a second over the whole track, each a linear
/// full-band peak from 0 to 1, with optional band peaks (ADR-021).
///
/// Every peak, full-band and band, is of the mono sum `(L + R) / 2` of the track's channels
/// over the entry's 1/150 s window, not of the louder channel: rekordbox's waveforms follow
/// the mono sum, and the mapping is calibrated on it (since 0.2.0).
///
/// The crate analyses no audio: the caller supplies the envelope, whose length is
/// [`WaveformDetail::entries_for`] the track's frames and sample rate. Every value is within 0..=1 and
/// none is NaN, and the bands, if any, have one entry per peak: [`new`](Self::new) refuses
/// anything else.
///
/// # Mapping
///
/// The mapping onto Pioneer's bytes is calibrated against rekordbox's waveforms of 92
/// tracks, from mono-sum envelopes, 5-fold cross-validated (ADR-021). `share` is
/// `(mid + high) / (low + mid + high)`, the high share is `high / (low + mid + high)`, and
/// dB is `20 · log10` of the root mean square of a window's values.
///
/// - **`PWV3`** ([`WaveformDetail::from_envelope`]): one column per entry, of height
///   `min(round(33 · peak^2.1), 31)`; its whiteness is `round(10 · share - 2.25)` within
///   0..=7 when bands are given, 7 (rekordbox's silence) when they sum to 0, and 5 without
///   bands.
/// - **`PWAV`** ([`WaveformPreview::from_envelope`]): column `j` of 400 covers the entries
///   `[j·n/400, (j+1)·n/400)`, in integer arithmetic. Its height is
///   `round(1.25 · dB + 29.5)` of the window's low band, or `round(1.85 · dB + 29)` of its
///   peaks without bands, within 2..=31. Its whiteness is 5 below height 5 and 4 below
///   height 11. Louder, it steps with the high share of the window's summed bands: 0 below
///   0.08, 2 below 0.17, else 3; or 2 without bands. Silence is `0xa2`, as rekordbox's.
/// - **`PWV2`** ([`TinyWaveformPreview::from_envelope`]): the same windows over 100
///   columns, of height `round(0.5 · dB + 17.5)` of the low band, or `round(0.75 · dB +
///   18)` of the peaks without bands, within 1..=15, without whiteness.
/// - **Short tracks**: a column whose window is empty, when the track has fewer entries
///   than columns, takes the previous column's byte, or 0 for the first. So the first
///   columns of a track shorter than 400 entries (2.67 s) are 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    peak: Vec<f32>,
    bands: Option<Bands>,
}

/// No value of an [`Envelope`] is NaN, so its `PartialEq` is an equivalence.
impl Eq for Envelope {}

/// The band peaks of an [`Envelope`]: one linear 0..1 peak per entry in each band, of the
/// band-filtered mono sum `(L + R) / 2` over the entry's 1/150 s window.
#[derive(Debug, Clone, PartialEq)]
pub struct Bands {
    /// Low band peaks.
    pub low: Vec<f32>,
    /// Mid band peaks.
    pub mid: Vec<f32>,
    /// High band peaks.
    pub high: Vec<f32>,
}

impl Envelope {
    /// An envelope of the full-band peaks `peak` and, optionally, the band peaks `bands`,
    /// all of the mono sum `(L + R) / 2` of the channels, one per 1/150 s window.
    ///
    /// # Errors
    ///
    /// [`EncodeError::ValueOutOfRange`]:
    /// - `"waveform envelope band length"` when a band's length differs from `peak`'s;
    /// - `"waveform envelope value"` when a value is outside 0..=1 or is NaN.
    pub fn new(peak: Vec<f32>, bands: Option<Bands>) -> Result<Self, EncodeError> {
        let band_values: Vec<&[f32]> = bands
            .iter()
            .flat_map(|bands| [&bands.low[..], &bands.mid[..], &bands.high[..]])
            .collect();
        if band_values.iter().any(|band| band.len() != peak.len()) {
            return Err(EncodeError::ValueOutOfRange {
                context: "waveform envelope band length",
            });
        }
        // `contains` is false for NaN.
        let valid = |values: &[f32]| values.iter().all(|v| (0.0..=1.0).contains(v));
        if !valid(&peak) || !band_values.iter().all(|band| valid(band)) {
            return Err(EncodeError::ValueOutOfRange {
                context: "waveform envelope value",
            });
        }
        Ok(Self { peak, bands })
    }

    /// The full-band peaks of the mono sum `(L + R) / 2`, one per 1/150 s entry.
    pub fn peak(&self) -> &[f32] {
        &self.peak
    }

    /// The band peaks of the mono sum `(L + R) / 2`, one per 1/150 s entry, if given.
    pub fn bands(&self) -> Option<&Bands> {
        self.bands.as_ref()
    }
}

/// The whiteness of a `PWV3` entry without bands, and of a quiet `PWAV` column: 5,
/// rekordbox's modal overview whiteness (its silent `PWAV` is `0xa2`, height 2 whiteness 5).
const NO_BANDS_WHITENESS: u8 = defaults::PWAV_FLAT_WHITENESS;

/// Largest whiteness: three bits.
const MAX_WHITENESS: u8 = 7;

/// `PWV3` height: `min(round(DETAIL_HEIGHT_SCALE · peak^DETAIL_HEIGHT_EXPONENT), 31)` of
/// the mono sum's peak, within 0..=31.
const DETAIL_HEIGHT_SCALE: f32 = 33.0;
const DETAIL_HEIGHT_EXPONENT: f32 = 2.1;

/// `PWV3` whiteness: `round(DETAIL_WHITENESS_SCALE · share - DETAIL_WHITENESS_OFFSET)`,
/// clamped to 0..=7, where `share` is `(mid + high) / (low + mid + high)` of the mono sum's
/// band peaks.
const DETAIL_WHITENESS_SCALE: f32 = 10.0;
const DETAIL_WHITENESS_OFFSET: f32 = 2.25;

/// The whiteness of a `PWV3` entry whose bands sum to 0: 7, as in rekordbox's silence,
/// `0xe0`.
const SILENT_DETAIL_WHITENESS: u8 = MAX_WHITENESS;

/// A `PWAV` column below this height is quiet, of whiteness [`NO_BANDS_WHITENESS`].
const PREVIEW_QUIET_HEIGHT: u8 = 5;

/// A `PWAV` column of at least [`PREVIEW_QUIET_HEIGHT`] but below this height is hushed, of
/// whiteness [`PREVIEW_HUSHED_WHITENESS`].
const PREVIEW_HUSHED_HEIGHT: u8 = 11;
const PREVIEW_HUSHED_WHITENESS: u8 = 4;

/// A loud `PWAV` column's whiteness steps with the high band's share
/// `high / (low + mid + high)` of its summed bands: [`PREVIEW_DULL_WHITENESS`] below
/// [`PREVIEW_DULL_SHARE`], [`PREVIEW_MIXED_WHITENESS`] below [`PREVIEW_MIXED_SHARE`], else
/// [`PREVIEW_BRIGHT_WHITENESS`]; [`PREVIEW_NO_BANDS_WHITENESS`] without bands.
const PREVIEW_DULL_SHARE: f32 = 0.08;
const PREVIEW_MIXED_SHARE: f32 = 0.17;
const PREVIEW_DULL_WHITENESS: u8 = 0;
const PREVIEW_MIXED_WHITENESS: u8 = 2;
const PREVIEW_BRIGHT_WHITENESS: u8 = 3;
const PREVIEW_NO_BANDS_WHITENESS: u8 = 2;

/// A preview column's height curve: `round(per_db · dB + offset)` clamped to
/// `floor..=max`, where dB is `20 · log10` of the rms over the column's window of the low
/// band, or of the peaks without bands. A window of rms 0 has the floor height.
struct Curve {
    per_db: f32,
    offset: f32,
    floor: u8,
    max: u8,
}

/// The floor of a `PWAV` height: rekordbox's silent `PWAV` is height 2.
const PREVIEW_FLOOR: u8 = 2;

/// The floor of a `PWV2` height: rekordbox's silent `PWV2` is height 1.
const TINY_FLOOR: u8 = 1;

/// `PWAV` height from the low band's rms.
const PREVIEW_LOW_CURVE: Curve = Curve {
    per_db: 1.25,
    offset: 29.5,
    floor: PREVIEW_FLOOR,
    max: MAX_HEIGHT,
};

/// `PWAV` height from the peaks' rms, without bands.
const PREVIEW_PEAK_CURVE: Curve = Curve {
    per_db: 1.85,
    offset: 29.0,
    floor: PREVIEW_FLOOR,
    max: MAX_HEIGHT,
};

/// `PWV2` height from the low band's rms.
const TINY_LOW_CURVE: Curve = Curve {
    per_db: 0.5,
    offset: 17.5,
    floor: TINY_FLOOR,
    max: MAX_TINY_HEIGHT,
};

/// `PWV2` height from the peaks' rms, without bands.
const TINY_PEAK_CURVE: Curve = Curve {
    per_db: 0.75,
    offset: 18.0,
    floor: TINY_FLOOR,
    max: MAX_TINY_HEIGHT,
};

impl Curve {
    /// The height of a window of root mean square `rms`, within 0..=1.
    fn height(&self, rms: f32) -> u8 {
        if rms <= 0.0 {
            return self.floor;
        }
        let db = 20.0 * rms.log10();
        let height = (self.per_db * db + self.offset).round();
        // Clamped to floor..=max, so the cast neither truncates nor saturates.
        height.clamp(f32::from(self.floor), f32::from(self.max)) as u8
    }
}

/// `min(round(33 · peak^2.1), 31)`; `peak` is within 0..=1, so the height is within 0..=31.
fn detail_height(peak: f32) -> u8 {
    let height = (DETAIL_HEIGHT_SCALE * peak.powf(DETAIL_HEIGHT_EXPONENT)).round();
    // Clamped to 0..=31, so the cast neither truncates nor saturates.
    height.min(f32::from(MAX_HEIGHT)) as u8
}

/// `(mid + high) / (low + mid + high)`, or `None` when the sum is 0.
fn share(low: f32, mid: f32, high: f32) -> Option<f32> {
    let sum = low + mid + high;
    // `mid + high <= sum`, so the share is within 0..=1.
    (sum > 0.0).then(|| (mid + high) / sum)
}

/// A `PWAV` or `PWV3` column byte: whiteness in the high three bits, height in the low five.
fn column(whiteness: u8, height: u8) -> u8 {
    (whiteness << 5) | height
}

/// Root mean square of `values`, which is not empty.
fn rms(values: &[f32]) -> f32 {
    (values.iter().map(|v| v * v).sum::<f32>() / values.len() as f32).sqrt()
}

impl Envelope {
    /// The band share of the entries in `window`, from their summed bands, or `None`
    /// without bands or band energy.
    fn share(&self, window: Range<usize>) -> Option<f32> {
        let bands = self.bands.as_ref()?;
        let sum = |band: &[f32]| band[window.clone()].iter().sum::<f32>();
        share(sum(&bands.low), sum(&bands.mid), sum(&bands.high))
    }

    /// The `PWV3` whiteness of entry `i`.
    fn detail_whiteness(&self, i: usize) -> u8 {
        if self.bands.is_none() {
            return NO_BANDS_WHITENESS;
        }
        self.share(i..i + 1)
            .map_or(SILENT_DETAIL_WHITENESS, |share| {
                let whiteness = (DETAIL_WHITENESS_SCALE * share - DETAIL_WHITENESS_OFFSET).round();
                // Clamped to 0..=7, so the cast neither truncates nor saturates.
                whiteness.clamp(0.0, f32::from(MAX_WHITENESS)) as u8
            })
    }

    /// The preview height of `window`, which is not empty: `low` over the low band's rms,
    /// or `peak` over the peaks' rms without bands.
    fn preview_height(&self, window: Range<usize>, low: &Curve, peak: &Curve) -> u8 {
        match &self.bands {
            Some(bands) => low.height(rms(&bands.low[window])),
            None => peak.height(rms(&self.peak[window])),
        }
    }

    /// The `PWAV` whiteness of `window` whose column has height `height`: quiet below
    /// [`PREVIEW_QUIET_HEIGHT`], hushed below [`PREVIEW_HUSHED_HEIGHT`], otherwise a step of
    /// the summed bands' high share, or [`PREVIEW_NO_BANDS_WHITENESS`] without bands.
    fn preview_whiteness(&self, window: Range<usize>, height: u8) -> u8 {
        if height < PREVIEW_QUIET_HEIGHT {
            return NO_BANDS_WHITENESS;
        }
        if height < PREVIEW_HUSHED_HEIGHT {
            return PREVIEW_HUSHED_WHITENESS;
        }
        let Some(bands) = &self.bands else {
            return PREVIEW_NO_BANDS_WHITENESS;
        };
        let sum = |band: &[f32]| band[window.clone()].iter().sum::<f32>();
        let (low, mid, high) = (sum(&bands.low), sum(&bands.mid), sum(&bands.high));
        let total = low + mid + high;
        // No band energy means no low band either, so the floor height: quiet. Kept for
        // completeness.
        if total <= 0.0 {
            return NO_BANDS_WHITENESS;
        }
        match high / total {
            share if share < PREVIEW_DULL_SHARE => PREVIEW_DULL_WHITENESS,
            share if share < PREVIEW_MIXED_SHARE => PREVIEW_MIXED_WHITENESS,
            _ => PREVIEW_BRIGHT_WHITENESS,
        }
    }

    /// `count` columns, column `j` made by `make` from the entries
    /// `[j·n/count, (j+1)·n/count)`; a column whose window is empty takes the previous
    /// column's byte, or 0 for the first.
    fn columns(&self, count: usize, make: impl Fn(Range<usize>) -> u8) -> Vec<u8> {
        let n = self.peak.len();
        let bound = |j: usize| {
            let at = j as u64 * n as u64 / count as u64;
            usize::try_from(at).expect("at most n")
        };
        let mut previous = 0;
        (0..count)
            .map(|j| {
                let window = bound(j)..bound(j + 1);
                if !window.is_empty() {
                    previous = make(window);
                }
                previous
            })
            .collect()
    }
}

impl WaveformDetail {
    /// The detail of `envelope`: one column per entry, of height
    /// `min(round(33 · peak^2.1), 31)` and the band whiteness (see the
    /// [mapping](Envelope#mapping)).
    pub fn from_envelope(envelope: &Envelope) -> Self {
        let columns = (0..envelope.peak.len())
            .map(|i| {
                column(
                    envelope.detail_whiteness(i),
                    detail_height(envelope.peak[i]),
                )
            })
            .collect();
        Self::new(columns)
    }
}

impl WaveformPreview {
    /// The preview of `envelope`: [`PREVIEW_COLUMNS`] columns, each of a height from the
    /// rms of its window's low band (or peaks) in dB, and a whiteness from its height and
    /// summed bands (see the [mapping](Envelope#mapping)).
    pub fn from_envelope(envelope: &Envelope) -> Self {
        Self::new(envelope.columns(PREVIEW_COLUMNS, |window| {
            let height =
                envelope.preview_height(window.clone(), &PREVIEW_LOW_CURVE, &PREVIEW_PEAK_CURVE);
            column(envelope.preview_whiteness(window, height), height)
        }))
    }
}

impl TinyWaveformPreview {
    /// The tiny preview of `envelope`: [`TINY_PREVIEW_COLUMNS`] columns, each of a height
    /// from the rms of its window's low band (or peaks) in dB (see the
    /// [mapping](Envelope#mapping)).
    pub fn from_envelope(envelope: &Envelope) -> Self {
        Self::new(envelope.columns(TINY_PREVIEW_COLUMNS, |window| {
            envelope.preview_height(window, &TINY_LOW_CURVE, &TINY_PEAK_CURVE)
        }))
    }
}

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;

    use super::*;

    fn value_error() -> EncodeError {
        EncodeError::ValueOutOfRange {
            context: "waveform envelope value",
        }
    }

    fn bands(low: Vec<f32>, mid: Vec<f32>, high: Vec<f32>) -> Option<Bands> {
        Some(Bands { low, mid, high })
    }

    fn peaks(peak: Vec<f32>) -> Envelope {
        Envelope::new(peak, None).expect("a valid envelope")
    }

    #[test]
    fn values_within_zero_to_one_are_accepted() {
        let envelope = Envelope::new(
            vec![0.0, 0.5, 1.0],
            bands(vec![1.0; 3], vec![0.0; 3], vec![0.25; 3]),
        )
        .unwrap();
        assert_eq!(envelope.peak(), [0.0, 0.5, 1.0]);
        assert_eq!(envelope.bands().unwrap().high, [0.25; 3]);
        assert!(Envelope::new(vec![], None).unwrap().bands().is_none());
    }

    #[test]
    fn peaks_outside_zero_to_one_or_nan_are_refused() {
        for bad in [-0.01, 1.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                Envelope::new(vec![0.5, bad], None),
                Err(value_error()),
                "{bad}"
            );
        }
    }

    #[test]
    fn band_values_outside_zero_to_one_or_nan_are_refused() {
        for bad in [-0.01, 1.01, f32::NAN] {
            let ok = || vec![0.5; 2];
            for bands in [
                bands(vec![0.5, bad], ok(), ok()),
                bands(ok(), vec![bad, 0.5], ok()),
                bands(ok(), ok(), vec![0.5, bad]),
            ] {
                assert_eq!(Envelope::new(ok(), bands), Err(value_error()), "{bad}");
            }
        }
    }

    #[test]
    fn bands_of_another_length_than_the_peaks_are_refused() {
        let error = Err(EncodeError::ValueOutOfRange {
            context: "waveform envelope band length",
        });
        let (two, three) = (|| vec![0.5; 2], || vec![0.5; 3]);
        assert_eq!(Envelope::new(two(), bands(three(), two(), two())), error);
        assert_eq!(Envelope::new(two(), bands(two(), three(), two())), error);
        assert_eq!(Envelope::new(two(), bands(two(), two(), vec![])), error);
    }

    /// Whiteness 5, rekordbox's modal overview whiteness, in the high three bits: PWV3's
    /// whiteness without bands, and a quiet PWAV column's.
    const NO_BANDS: u8 = 5 << 5;

    /// Whiteness 2 in the high three bits: a loud PWAV column's (height 11 or more) without
    /// bands.
    const LOUD: u8 = 2 << 5;

    #[test]
    fn a_silent_envelope_maps_to_rekordboxs_silence() {
        let envelope = peaks(vec![0.0; 600]);
        assert_eq!(
            WaveformDetail::from_envelope(&envelope).data(),
            [NO_BANDS; 600]
        );
        // 0xa2, rekordbox's PWAV of a silent track: the floor height 2, quiet whiteness 5.
        assert_eq!(
            WaveformPreview::from_envelope(&envelope).data(),
            [NO_BANDS | 2; 400]
        );
        // 1, rekordbox's PWV2 of a silent track: the floor height.
        assert_eq!(
            TinyWaveformPreview::from_envelope(&envelope).data(),
            [1; 100]
        );
    }

    #[test]
    fn a_full_envelope_maps_to_the_calibrated_tops() {
        let envelope = peaks(vec![1.0; 600]);
        // round(33 · 1^2.1) = 33, capped at 31.
        assert_eq!(
            WaveformDetail::from_envelope(&envelope).data(),
            [NO_BANDS | 31; 600]
        );
        // 0 dB: round(29), loud, so whiteness 2 without bands.
        assert_eq!(
            WaveformPreview::from_envelope(&envelope).data(),
            [LOUD | 29; 400]
        );
        // 0 dB: round(18), clamped to 15.
        assert_eq!(
            TinyWaveformPreview::from_envelope(&envelope).data(),
            [15; 100]
        );
    }

    /// `n` entries rising linearly from 0 to 1.
    fn ramp(n: u16) -> Envelope {
        let last = f32::from(n - 1);
        peaks((0..n).map(|i| f32::from(i) / last).collect())
    }

    #[test]
    fn a_ramp_maps_to_the_calibrated_curves() {
        // 800 entries: two a PWAV column, eight a PWV2 column.
        let envelope = ramp(800);
        let detail: Vec<u8> = WaveformDetail::from_envelope(&envelope).heights().collect();
        assert_eq!(detail.len(), 800);
        // min(round(33 · (i / 799)^2.1), 31): 7.72 at 400, 18.08 at 600, 33 capped at 799.
        assert_eq!(
            [detail[0], detail[400], detail[600], detail[799]],
            [0, 8, 18, 31]
        );
        let preview = WaveformPreview::from_envelope(&envelope);
        let heights: Vec<u8> = preview.heights().collect();
        // Without bands, round(1.85 · dB(rms of the window's peaks) + 29), at least 2:
        // column 100 is -12.01 dB, so 6.78; column 150 -8.49 dB, 13.29; column 200 -6.00 dB,
        // 17.90; column 300 -2.48 dB, 24.41; column 399 -0.005 dB, 28.99. Column 0 is far
        // below the floor.
        assert_eq!(
            [
                heights[0],
                heights[100],
                heights[150],
                heights[200],
                heights[300],
                heights[399]
            ],
            [2, 7, 13, 18, 24, 29]
        );
        let whiteness: Vec<u8> = preview.whitenesses().collect();
        // Below height 5, 5; below 11, 4; louder, 2 without bands.
        assert_eq!([whiteness[0], whiteness[100], whiteness[399]], [5, 4, 2]);
        let tiny: Vec<u8> = TinyWaveformPreview::from_envelope(&envelope)
            .heights()
            .collect();
        // round(0.75 · dB + 18), within 1..=15: column 25 is -11.88 dB, so 9.09; column 50
        // -5.93 dB, 13.55; column 99 -0.04 dB, 17.97 clamped to 15.
        assert_eq!([tiny[0], tiny[25], tiny[50], tiny[99]], [1, 9, 14, 15]);
    }

    #[test]
    fn windows_are_cut_in_integer_arithmetic() {
        // 1,000 entries, 2.5 a column: column 0 is [0, 2), column 1 [2, 5), column 2 [5, 7).
        // A lone 1 in a window of 3 is an rms of -4.77 dB: round(20.17) = 20; in a window of
        // 2, -3.01 dB: round(23.43) = 23.
        let mut peak = vec![0.0; 1_000];
        peak[2] = 1.0;
        let preview: Vec<u8> = WaveformPreview::from_envelope(&peaks(peak.clone()))
            .heights()
            .collect();
        assert_eq!(preview[..3], [2, 20, 2]);
        peak[2] = 0.0;
        peak[5] = 1.0;
        let preview: Vec<u8> = WaveformPreview::from_envelope(&peaks(peak))
            .heights()
            .collect();
        assert_eq!(preview[..3], [2, 2, 23]);
    }

    #[test]
    fn whiteness_is_the_mid_and_high_bands_share() {
        let entry = |low, mid, high| {
            let envelope = Envelope::new(vec![1.0], bands(vec![low], vec![mid], vec![high]));
            let detail = WaveformDetail::from_envelope(&envelope.unwrap());
            detail.whitenesses().next().unwrap()
        };
        // round(10 · (mid + high) / (low + mid + high) - 2.25), within 0..=7.
        assert_eq!(entry(1.0, 0.0, 0.0), 0);
        // 3.33 - 2.25 = 1.08; 5 - 2.25 = 2.75; 6.67 - 2.25 = 4.42.
        assert_eq!(entry(1.0, 0.5, 0.0), 1);
        assert_eq!(entry(0.5, 0.25, 0.25), 3);
        assert_eq!(entry(0.3, 0.3, 0.3), 4);
        // 10 - 2.25 = 7.75, clamped to 7, from the mid band as from the high.
        assert_eq!(entry(0.0, 1.0, 0.0), 7);
        assert_eq!(entry(0.0, 0.0, 0.5), 7);
        // No band energy: silence, which rekordbox writes as 0xe0, whiteness 7.
        assert_eq!(entry(0.0, 0.0, 0.0), 7);
    }

    /// Whiteness 4 in the high three bits: a PWAV column of height 5 to 10.
    const HUSHED: u8 = 4 << 5;

    #[test]
    fn preview_whiteness_is_5_below_height_5_and_4_below_height_11() {
        // Without bands, round(1.85 · dB + 29): 0.21 is -13.56 dB, so round(3.92) = 4;
        // 0.225 -12.96 dB, round(5.03) = 5; 0.305 -10.31 dB, round(9.92) = 10; 0.33
        // -9.63 dB, round(11.19) = 11, loud.
        let preview = |p| WaveformPreview::from_envelope(&peaks(vec![p; 800]));
        assert_eq!(preview(0.21).data(), [NO_BANDS | 4; 400]);
        assert_eq!(preview(0.225).data(), [HUSHED | 5; 400]);
        assert_eq!(preview(0.305).data(), [HUSHED | 10; 400]);
        assert_eq!(preview(0.33).data(), [LOUD | 11; 400]);
    }

    #[test]
    fn loud_preview_whiteness_steps_with_the_high_bands_share() {
        // Low 0.5 is height 22, loud; the high band's share of the summed bands is 0 below
        // 0.08, 2 below 0.17, else 3. The mid band only dilutes the share.
        let whiteness = |mid: f32, high: f32| {
            let envelope = Envelope::new(
                vec![1.0; 800],
                bands(vec![0.5; 800], vec![mid; 800], vec![high; 800]),
            );
            let preview = WaveformPreview::from_envelope(&envelope.unwrap());
            assert!(preview.heights().all(|h| h == 22));
            let whiteness: Vec<u8> = preview.whitenesses().collect();
            assert!(whiteness.iter().all(|&w| w == whiteness[0]));
            whiteness[0]
        };
        // high / (0.5 + high): 0.05, 0.12, 0.2.
        assert_eq!(whiteness(0.0, 0.5 * 0.05 / 0.95), 0);
        assert_eq!(whiteness(0.0, 0.5 * 0.12 / 0.88), 2);
        assert_eq!(whiteness(0.0, 0.125), 3);
        // A loud mid band without high is still 0.
        assert_eq!(whiteness(1.0, 0.0), 0);
    }

    #[test]
    fn preview_heights_follow_the_low_band_and_whiteness_the_windows_summed_bands() {
        // Two entries a column, low 0.5 (-6.02 dB: round(1.25 · -6.02 + 29.5) = 22) and
        // mid and high 1, a high share of 0.4: 3. The peaks don't count.
        // Column 0: entry 0 has no mid or high, entry 1 mid and high 0.1: summed high share
        // 0.1 / 1.2 = 0.083, so 2 (entry 0 alone would be 0, entry 1 alone 2).
        // Column 1 has no low band: height 2, quiet, so 5. Column 2: no mid or high, 0.
        let mut low = vec![0.5; 800];
        let mut mid = vec![1.0; 800];
        (low[2], low[3]) = (0.0, 0.0);
        (mid[0], mid[1], mid[4], mid[5]) = (0.0, 0.1, 0.0, 0.0);
        let high = mid.clone();
        let envelope = Envelope::new(vec![1.0; 800], bands(low, mid, high)).unwrap();
        let preview = WaveformPreview::from_envelope(&envelope);
        let heights: Vec<u8> = preview.heights().collect();
        assert_eq!(heights[..4], [22, 2, 22, 22]);
        assert!(heights[2..].iter().all(|&h| h == 22));
        let whiteness: Vec<u8> = preview.whitenesses().collect();
        assert_eq!(whiteness[..4], [2, 5, 0, 3]);
        // PWV2 from the low band too, without whiteness: column 0's rms, with two of eight
        // entries 0, is -7.27 dB, so round(0.5 · -7.27 + 17.5) = 14; the rest -6.02 dB, 14.
        assert_eq!(
            TinyWaveformPreview::from_envelope(&envelope).data(),
            [14; 100]
        );
    }

    #[test]
    fn tiny_heights_follow_the_calibrated_low_band_curve() {
        // round(0.5 · dB + 17.5) of the low band's rms, within 1..=15: 0.05 is -26.02 dB, so
        // round(4.49) = 4; 0.07 -23.10 dB, round(5.95) = 6; 0.3 -10.46 dB, round(12.27) =
        // 12; 1 is 0 dB, 17.5 clamped to 15.
        let tiny = |low| {
            let silent = || vec![0.0; 800];
            let envelope = Envelope::new(vec![1.0; 800], bands(vec![low; 800], silent(), silent()));
            TinyWaveformPreview::from_envelope(&envelope.unwrap())
        };
        assert_eq!(tiny(0.05).data(), [4; 100]);
        assert_eq!(tiny(0.07).data(), [6; 100]);
        assert_eq!(tiny(0.3).data(), [12; 100]);
        assert_eq!(tiny(1.0).data(), [15; 100]);
    }

    #[test]
    fn a_track_shorter_than_the_columns_repeats_the_previous_column() {
        // 50 entries falling from 1 to 0. PWAV column j covers [50j/400, 50(j+1)/400):
        // columns 0 to 6 are empty, column 7 is entry 0, 8 to 14 empty, 15 entry 1, ...
        let envelope = peaks((0..50u16).map(|i| 1.0 - f32::from(i) / 49.0).collect());
        let preview = WaveformPreview::from_envelope(&envelope);
        let data = preview.data();
        assert_eq!(data.len(), 400);
        // Empty before any entry: 0, not even the floor height or a whiteness.
        assert_eq!(data[..7], [0; 7]);
        assert_eq!(data[7..15], [LOUD | 29; 8]);
        assert_eq!(data[399], NO_BANDS | 2);
        // PWV2 column k covers [k/2, (k+1)/2): odd columns hold entry (k-1)/2, even ones
        // are empty and take the previous column's.
        let tiny = TinyWaveformPreview::from_envelope(&envelope);
        assert_eq!(tiny.data().len(), 100);
        assert_eq!(tiny.data()[..4], [0, 15, 15, 15]);
        assert_eq!(tiny.data()[99], 1);
        assert_eq!(WaveformDetail::from_envelope(&envelope).data().len(), 50);
    }

    #[test]
    fn a_track_shorter_than_400_but_not_100_entries() {
        // 150 entries of 1: every PWV2 window holds one or two entries; PWAV columns 0 and 1
        // are empty, column 2 is [0, 1).
        let envelope = peaks(vec![1.0; 150]);
        assert_eq!(
            TinyWaveformPreview::from_envelope(&envelope).data(),
            [15; 100]
        );
        let preview = WaveformPreview::from_envelope(&envelope);
        assert_eq!(preview.data()[..3], [0, 0, LOUD | 29]);
        assert!(preview.data()[2..].iter().all(|&c| c == LOUD | 29));
    }

    #[test]
    fn an_empty_envelope_maps_to_zero_columns() {
        let envelope = peaks(vec![]);
        assert!(WaveformDetail::from_envelope(&envelope).data().is_empty());
        assert_eq!(WaveformPreview::from_envelope(&envelope).data(), [0; 400]);
        assert_eq!(
            TinyWaveformPreview::from_envelope(&envelope).data(),
            [0; 100]
        );
    }

    fn envelope() -> impl Strategy<Value = Envelope> {
        (0usize..1_500, any::<bool>()).prop_flat_map(|(n, banded)| {
            let values = move || vec(0.0f32..=1.0, n);
            let bands = (values(), values(), values())
                .prop_map(move |(low, mid, high)| banded.then_some(Bands { low, mid, high }));
            (values(), bands).prop_map(|(peak, bands)| Envelope::new(peak, bands).unwrap())
        })
    }

    proptest! {
        #[test]
        fn mapped_waveforms_have_rekordboxs_columns_and_heights(envelope in envelope()) {
            let detail = WaveformDetail::from_envelope(&envelope);
            prop_assert_eq!(detail.data().len(), envelope.peak().len());
            let expected = envelope
                .peak()
                .iter()
                .map(|p| ((33.0 * p.powf(2.1)).round() as u8).min(31));
            prop_assert!(detail.heights().eq(expected));
            let preview = WaveformPreview::from_envelope(&envelope);
            prop_assert_eq!(preview.data().len(), 400);
            let tiny = TinyWaveformPreview::from_envelope(&envelope);
            prop_assert_eq!(tiny.data().len(), 100);
            prop_assert!(tiny.data().iter().all(|&c| c <= 15));
            // With no empty window, every column is at least its floor height, 2 or 1.
            let n = envelope.peak().len();
            prop_assert!(n < 400 || preview.heights().all(|h| h >= 2));
            prop_assert!(n < 100 || tiny.heights().all(|h| h >= 1));
        }
    }
}
