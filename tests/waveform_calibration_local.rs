//! Calibration of the envelope mapping (ADR-021) against rekordbox: maps MDMA's envelopes of
//! tracks with the library's `from_envelope` functions and compares the result with
//! rekordbox's own PWV3, PWAV and PWV2 of the same audio, over several fixture sets. Skips a
//! set whose fixtures are missing. Prints counts and metrics only, never names.

mod common;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cdj_media::anlz::{
    AnlzFile, Bands, Envelope, TinyWaveformPreview, WaveformDetail, WaveformPreview,
};

/// The compared quantities, in the order of [`metrics`]' pairs of old and new metrics.
const QUANTITIES: [&str; 7] = [
    "PWV3 height",
    "PWV3 whiteness",
    "PWAV height",
    "PWAV whiteness",
    "PWV2 height",
    "PWAV h, no bands",
    "PWV2 h, no bands",
];

/// One fixture set: MDMA's envelopes of some tracks, a rekordbox export holding (some of)
/// the same audio, how many tracks pair after deduplication against the earlier sets, and
/// the largest MAE of each of [`QUANTITIES`], just past the achieved values.
struct Set {
    name: &'static str,
    envelopes: &'static str,
    anlz: &'static str,
    pairs: usize,
    mae_bounds: [f64; 7],
}

/// The fixture sets, in deduplication order: a track already paired in an earlier set is
/// dropped from a later one.
const SETS: [Set; 4] = [
    Set {
        name: "hw1",
        envelopes: "monosum/hw1",
        anlz: "rekordbox-hw1/PIONEER/USBANLZ",
        pairs: 6,
        mae_bounds: [0.33, 0.48, 1.80, 1.26, 1.33, 2.24, 1.38],
    },
    Set {
        name: "ronas",
        envelopes: "monosum/ronas-set",
        anlz: "rekordbox-ronas/PIONEER/USBANLZ",
        pairs: 4,
        mae_bounds: [0.27, 0.47, 3.13, 1.44, 1.70, 3.08, 1.96],
    },
    Set {
        name: "calib",
        envelopes: "monosum/cdj-media-calib",
        anlz: "rekordbox-calib16-dedup/PIONEER/USBANLZ",
        pairs: 16,
        mae_bounds: [0.27, 0.48, 2.22, 1.11, 1.62, 2.93, 2.20],
    },
    Set {
        name: "november-vibe",
        envelopes: "monosum/november-vibe",
        anlz: "real-stick/PIONEER/USBANLZ",
        pairs: 66,
        mae_bounds: [0.39, 0.48, 1.72, 0.98, 1.10, 2.38, 1.33],
    },
];

/// Bounds over all sets' tracks, `(largest MAE, smallest exact %, smallest within ±1 %)` for
/// each of [`QUANTITIES`], just past the achieved values; asserted when every set is present.
const OVERALL_BOUNDS: [(f64, f64, f64); 7] = [
    (0.36, 67.3, 97.3),
    (0.48, 59.6, 94.0),
    (1.87, 25.2, 56.6),
    (1.04, 43.9, 67.2),
    (1.23, 33.2, 70.8),
    (2.50, 18.0, 41.7),
    (1.51, 32.1, 62.2),
];

/// The smallest correlation between rekordbox's PWV3 heights and `min(33 · peak^2.1, 31)`
/// for an envelope to pair with a rekordbox analysis.
const MIN_CORRELATION: f64 = 0.9;

/// The most entries of a track that [`correlation`] looks at.
const CORRELATION_SAMPLES: usize = 3_000;

/// MDMA's envelope of a track, with its audio hash.
#[derive(Clone)]
struct MdmaEnvelope {
    audio_hash: String,
    envelope: Envelope,
}

/// One track: MDMA's envelope and rekordbox's waveforms of the same audio.
struct Pair {
    audio_hash: String,
    envelope: Envelope,
    detail: WaveformDetail,
    preview: WaveformPreview,
    tiny: TinyWaveformPreview,
}

/// The `ANLZ0000.EXT` files under `dir` that have an `ANLZ0000.DAT` beside them, sorted.
fn ext_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("read directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|n| n == "ANLZ0000.EXT")
                && path.with_extension("DAT").is_file()
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// The array `key` of an envelope JSON as `f32`s.
fn values(json: &serde_json::Value, key: &str) -> Vec<f32> {
    json[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} array"))
        .iter()
        .map(|v| v.as_f64().expect("number") as f32)
        .collect()
}

/// Every MDMA envelope under `dir`, with its bands, sorted by file name. Each must be of the
/// mono sum (`"mix": "mono-sum"`), as the mapping is calibrated on it; MDMA's older
/// envelopes, of the louder channel, say `"loudest-channel"`.
fn envelopes(dir: &Path) -> Vec<MdmaEnvelope> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read envelopes")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.to_string_lossy().ends_with(".waveform.json"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| {
            let json: serde_json::Value =
                serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json");
            assert_eq!(json["per_second"], 150, "per_second");
            assert_eq!(json["mix"], "mono-sum", "mix");
            let bands = Bands {
                low: values(&json, "low"),
                mid: values(&json, "mid"),
                high: values(&json, "high"),
            };
            MdmaEnvelope {
                audio_hash: json["audio_hash"].as_str().expect("audio_hash").to_owned(),
                envelope: Envelope::new(values(&json, "peak"), Some(bands))
                    .expect("a valid envelope"),
            }
        })
        .collect()
}

/// Pearson correlation between rekordbox's PWV3 `heights` and `min(33 · peak^2.1, 31)`, over
/// their common length, sampling at most about [`CORRELATION_SAMPLES`] entries. NaN when
/// either is constant or empty.
fn correlation(heights: &[u8], peak: &[f32]) -> f64 {
    let n = heights.len().min(peak.len());
    let step = (n / CORRELATION_SAMPLES).max(1);
    let (xs, ys): (Vec<f64>, Vec<f64>) = (0..n)
        .step_by(step)
        .map(|i| {
            let y = (33.0 * f64::from(peak[i]).powf(2.1)).min(31.0);
            (f64::from(heights[i]), y)
        })
        .unzip();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let (mx, my) = (mean(&xs), mean(&ys));
    let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
    for (x, y) in xs.iter().zip(&ys) {
        let (dx, dy) = (x - mx, y - my);
        sxy += dx * dy;
        sxx += dx * dx;
        syy += dy * dy;
    }
    sxy / (sxx * syy).sqrt()
}

/// The tracks of `set`, or `None` when a fixture is missing. Each rekordbox analysis pairs
/// with the envelope, of a length within ±1 of its PWV3's, whose shape correlates best with
/// its PWV3 heights, when that correlation is at least [`MIN_CORRELATION`] and the envelope
/// isn't paired already.
fn pairs(set: &Set) -> Option<Vec<Pair>> {
    let envelope_dir = common::local_fixture(set.envelopes)?;
    let anlz_dir = common::local_fixture(set.anlz)?;
    let envelopes = envelopes(&envelope_dir);
    let mut paired = vec![false; envelopes.len()];
    let mut out = Vec::new();
    for ext_path in ext_files(&anlz_dir) {
        let ext = AnlzFile::from_bytes(&std::fs::read(&ext_path).expect("read")).expect(".EXT");
        let Some(detail) = ext.waveform_detail() else {
            continue;
        };
        let heights: Vec<u8> = detail.heights().collect();
        let best = envelopes
            .iter()
            .enumerate()
            .filter(|(_, e)| e.envelope.peak().len().abs_diff(heights.len()) <= 1)
            .map(|(i, e)| (i, correlation(&heights, e.envelope.peak())))
            .filter(|(_, r)| !r.is_nan())
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, r)) = best else {
            continue;
        };
        if r < MIN_CORRELATION || paired[i] {
            continue;
        }
        paired[i] = true;
        let dat_path = ext_path.with_extension("DAT");
        let dat = AnlzFile::from_bytes(&std::fs::read(dat_path).expect("read")).expect(".DAT");
        let MdmaEnvelope {
            audio_hash,
            envelope,
        } = envelopes[i].clone();
        out.push(Pair {
            audio_hash,
            envelope,
            detail: detail.clone(),
            preview: dat.waveform_preview().expect("PWAV").clone(),
            tiny: dat.tiny_waveform_preview().expect("PWV2").clone(),
        });
    }
    Some(out)
}

/// Agreement of mapped values with rekordbox's.
#[derive(Debug, Default, Clone, Copy)]
struct Metrics {
    count: usize,
    abs_error: u64,
    exact: usize,
    within_one: usize,
}

impl Metrics {
    fn add(&mut self, mapped: impl Iterator<Item = u8>, rekordbox: impl Iterator<Item = u8>) {
        for (a, b) in mapped.zip(rekordbox) {
            let d = a.abs_diff(b);
            self.count += 1;
            self.abs_error += u64::from(d);
            self.exact += usize::from(d == 0);
            self.within_one += usize::from(d <= 1);
        }
    }

    fn merge(&mut self, other: &Self) {
        self.count += other.count;
        self.abs_error += other.abs_error;
        self.exact += other.exact;
        self.within_one += other.within_one;
    }

    fn mae(&self) -> f64 {
        self.abs_error as f64 / self.count as f64
    }

    fn exact_pct(&self) -> f64 {
        100.0 * self.exact as f64 / self.count as f64
    }

    fn within_one_pct(&self) -> f64 {
        100.0 * self.within_one as f64 / self.count as f64
    }
}

/// The 0.1.2 mapping, calibrated on envelopes of the louder channel, for comparison: what the
/// mono-sum envelopes map to without the 0.2.0 recalibration. PWV3 height
/// `round(28 · peak^2.5)` and whiteness `round(12.5 · share - 4.5)`; PWAV height
/// `round(1.35 · dB + 29.5)` of the low band or `round(2.15 · dB + 27)` of the peaks; PWV2
/// height `round(0.5 · dB + 17.5)` of the low band or `round(0.55 · dB + 15.5)` of the
/// peaks; the PWAV whiteness steps as now.
mod old {
    use std::ops::Range;

    use super::Envelope;

    /// `round(x)` within `floor..=max`.
    fn clamped(x: f32, floor: u8, max: u8) -> u8 {
        x.round().clamp(f32::from(floor), f32::from(max)) as u8
    }

    /// `round(per_db · dB(rms) + offset)` within `floor..=max`; the floor when `rms` is 0.
    fn curve(rms: f32, (per_db, offset): (f32, f32), floor: u8, max: u8) -> u8 {
        if rms <= 0.0 {
            return floor;
        }
        clamped(per_db * 20.0 * rms.log10() + offset, floor, max)
    }

    fn rms(values: &[f32]) -> f32 {
        (values.iter().map(|v| v * v).sum::<f32>() / values.len() as f32).sqrt()
    }

    // The paired tracks are all longer than 400 entries, so no window is empty.
    fn windows(n: usize, count: usize) -> impl Iterator<Item = Range<usize>> {
        (0..count).map(move |j| j * n / count..(j + 1) * n / count)
    }

    /// The summed low, mid and high band peaks of `window`.
    fn sums(envelope: &Envelope, window: Range<usize>) -> (f32, f32, f32) {
        let bands = envelope.bands().expect("bands");
        let sum = |band: &[f32]| band[window.clone()].iter().sum::<f32>();
        (sum(&bands.low), sum(&bands.mid), sum(&bands.high))
    }

    /// Heights over `count` windows of the low band's rms on `banded_curve` with bands, or
    /// the peaks' rms on `peak_curve` when not `banded`.
    fn heights(
        envelope: &Envelope,
        count: usize,
        banded: bool,
        (banded_curve, peak_curve): ((f32, f32), (f32, f32)),
        (floor, max): (u8, u8),
    ) -> Vec<u8> {
        windows(envelope.peak().len(), count)
            .map(|w| {
                if banded {
                    let low = &envelope.bands().expect("bands").low;
                    curve(rms(&low[w]), banded_curve, floor, max)
                } else {
                    curve(rms(&envelope.peak()[w]), peak_curve, floor, max)
                }
            })
            .collect()
    }

    pub fn detail_heights(envelope: &Envelope) -> Vec<u8> {
        let height = |p: f32| clamped(28.0 * p.powf(2.5), 0, 31);
        envelope.peak().iter().map(|&p| height(p)).collect()
    }

    pub fn detail_whitenesses(envelope: &Envelope) -> Vec<u8> {
        (0..envelope.peak().len())
            .map(|i| {
                let (low, mid, high) = sums(envelope, i..i + 1);
                let sum = low + mid + high;
                if sum > 0.0 {
                    clamped(12.5 * (mid + high) / sum - 4.5, 0, 7)
                } else {
                    7
                }
            })
            .collect()
    }

    pub fn preview_heights(envelope: &Envelope, banded: bool) -> Vec<u8> {
        heights(envelope, 400, banded, ((1.35, 29.5), (2.15, 27.0)), (2, 31))
    }

    pub fn tiny_heights(envelope: &Envelope, banded: bool) -> Vec<u8> {
        heights(envelope, 100, banded, ((0.5, 17.5), (0.55, 15.5)), (1, 15))
    }

    pub fn preview_whitenesses(envelope: &Envelope) -> Vec<u8> {
        let heights = preview_heights(envelope, true);
        windows(envelope.peak().len(), 400)
            .zip(heights)
            .map(|(w, height)| {
                let (low, mid, high) = sums(envelope, w);
                let total = low + mid + high;
                match height {
                    ..5 => 5,
                    5..11 => 4,
                    _ if total <= 0.0 => 5,
                    _ if high / total < 0.08 => 0,
                    _ if high / total < 0.17 => 2,
                    _ => 3,
                }
            })
            .collect()
    }
}

/// The 0.1.2 and the library's metrics of each of [`QUANTITIES`]: `[old, new]` per quantity.
/// PWV3 is compared over the shorter of the two lengths, which differ by at most 1.
fn metrics(pairs: &[Pair]) -> [[Metrics; 2]; 7] {
    let mut m = [[Metrics::default(); 2]; 7];
    for p in pairs {
        let e = &p.envelope;
        let flat = Envelope::new(e.peak().to_vec(), None).expect("valid");
        let detail = WaveformDetail::from_envelope(e);
        let preview = WaveformPreview::from_envelope(e);
        let tiny = TinyWaveformPreview::from_envelope(e);
        let flat_preview = WaveformPreview::from_envelope(&flat);
        let flat_tiny = TinyWaveformPreview::from_envelope(&flat);
        let rb = (&p.detail, &p.preview, &p.tiny);

        m[0][0].add(old::detail_heights(e).into_iter(), rb.0.heights());
        m[0][1].add(detail.heights(), rb.0.heights());
        m[1][0].add(old::detail_whitenesses(e).into_iter(), rb.0.whitenesses());
        m[1][1].add(detail.whitenesses(), rb.0.whitenesses());
        m[2][0].add(old::preview_heights(e, true).into_iter(), rb.1.heights());
        m[2][1].add(preview.heights(), rb.1.heights());
        m[3][0].add(old::preview_whitenesses(e).into_iter(), rb.1.whitenesses());
        m[3][1].add(preview.whitenesses(), rb.1.whitenesses());
        m[4][0].add(old::tiny_heights(e, true).into_iter(), rb.2.heights());
        m[4][1].add(tiny.heights(), rb.2.heights());
        m[5][0].add(old::preview_heights(e, false).into_iter(), rb.1.heights());
        m[5][1].add(flat_preview.heights(), rb.1.heights());
        m[6][0].add(old::tiny_heights(e, false).into_iter(), rb.2.heights());
        m[6][1].add(flat_tiny.heights(), rb.2.heights());
    }
    m
}

/// Prints `metrics` of `tracks` tracks under `label`: counts and metrics only.
fn report(label: &str, tracks: usize, metrics: &[[Metrics; 2]; 7]) {
    eprintln!("{label}: {tracks} tracks; mapped against rekordbox, 0.1.2 -> calibrated:");
    for (name, [old, new]) in QUANTITIES.iter().zip(metrics) {
        eprintln!(
            "  {name:17} n {:7}  MAE {:.3} -> {:.3}  exact {:5.1}% -> {:5.1}%  within ±1 {:5.1}% -> {:5.1}%",
            new.count,
            old.mae(),
            new.mae(),
            old.exact_pct(),
            new.exact_pct(),
            old.within_one_pct(),
            new.within_one_pct()
        );
    }
}

/// Acceptance test for the calibrated mapping (ADR-021): over the tracks of each fixture set,
/// MDMA's envelopes paired with rekordbox's analyses and deduplicated by audio hash, each
/// mapped quantity stays within bounds just past the calibrated values, so a regression
/// fails. Per-set bounds are asserted when that set and every earlier one are present (the
/// deduplication depends on them); the overall bounds when every set is. Prints counts and
/// metrics only.
#[test]
fn mapped_waveforms_match_rekordboxs() {
    let start = Instant::now();
    let mut seen = HashSet::new();
    let mut overall = [[Metrics::default(); 2]; 7];
    let mut tracks = 0;
    let mut all_present = true;
    let mut failures = Vec::new();
    for set in &SETS {
        let Some(mut pairs) = pairs(set) else {
            all_present = false;
            continue;
        };
        pairs.retain(|p| seen.insert(p.audio_hash.clone()));
        let m = metrics(&pairs);
        report(set.name, pairs.len(), &m);
        tracks += pairs.len();
        for (total, [old, new]) in overall.iter_mut().zip(&m) {
            total[0].merge(old);
            total[1].merge(new);
        }
        if !all_present {
            continue;
        }
        assert_eq!(pairs.len(), set.pairs, "{} tracks paired", set.name);
        for ((name, [_, new]), bound) in QUANTITIES.iter().zip(&m).zip(set.mae_bounds) {
            if new.mae() > bound {
                failures.push(format!(
                    "{} {name}: MAE {:.3} (bound {bound})",
                    set.name,
                    new.mae()
                ));
            }
        }
    }
    if tracks > 0 {
        report("overall", tracks, &overall);
    }
    if all_present {
        for ((name, [old, new]), (mae, exact, within)) in
            QUANTITIES.iter().zip(&overall).zip(OVERALL_BOUNDS)
        {
            // Not worse than 0.1.2; equal where 0.2.0 kept a constant (the PWV2 low curve).
            let ok = new.mae() <= old.mae()
                && new.mae() <= mae
                && new.exact_pct() >= exact
                && new.within_one_pct() >= within;
            if !ok {
                failures.push(format!(
                    "overall {name}: MAE {:.3} (old {:.3}, bound {mae}), exact {:.1}% \
                     (bound {exact}), within ±1 {:.1}% (bound {within})",
                    new.mae(),
                    old.mae(),
                    new.exact_pct(),
                    new.within_one_pct(),
                ));
            }
        }
    }
    eprintln!("calibration took {:.1} s", start.elapsed().as_secs_f64());
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
