//! Calibration of the envelope mapping (ADR-021) against rekordbox: maps MDMA's envelopes of
//! the hw1 tracks with the library's `from_envelope` functions and compares the result with
//! rekordbox's own PWV3, PWAV and PWV2 of the same audio. Skips itself when the fixtures are
//! missing. Prints counts and metrics only, never names.

mod common;

use std::path::{Path, PathBuf};

use cdj_media::anlz::{
    AnlzFile, Bands, Envelope, TinyWaveformPreview, WaveformDetail, WaveformPreview,
};

/// One hw1 track: MDMA's envelope and rekordbox's waveforms of the same audio.
struct Pair {
    envelope: Envelope,
    detail: WaveformDetail,
    preview: WaveformPreview,
    tiny: TinyWaveformPreview,
}

/// The `ANLZ0000.DAT` files under `dir`, sorted.
fn dat_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("read directory") {
            let path = entry.expect("directory entry").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.file_name().is_some_and(|n| n == "ANLZ0000.DAT") {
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

/// Every MDMA envelope under `dir`, with its bands.
fn envelopes(dir: &Path) -> Vec<Envelope> {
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
            let bands = Bands {
                low: values(&json, "low"),
                mid: values(&json, "mid"),
                high: values(&json, "high"),
            };
            Envelope::new(values(&json, "peak"), Some(bands)).expect("a valid envelope")
        })
        .collect()
}

/// The hw1 tracks, each matched with the one envelope as long as its PWV3, or `None` when a
/// fixture is missing.
fn pairs() -> Option<Vec<Pair>> {
    let envelope_dir = common::local_fixture("mdma-export/envelopes")?;
    let anlz_dir = common::local_fixture("rekordbox-hw1/PIONEER/USBANLZ")?;
    let mut envelopes = envelopes(&envelope_dir);
    let mut out = Vec::new();
    for dat_path in dat_files(&anlz_dir) {
        let dat = AnlzFile::from_bytes(&std::fs::read(&dat_path).expect("read")).expect(".DAT");
        let ext = std::fs::read(dat_path.with_extension("EXT")).expect("read .EXT");
        let ext = AnlzFile::from_bytes(&ext).expect(".EXT");
        let detail = ext.waveform_detail().expect("PWV3").clone();
        let n = detail.data().len();
        let matching: Vec<usize> = (0..envelopes.len())
            .filter(|&i| envelopes[i].peak().len() == n)
            .collect();
        assert_eq!(matching.len(), 1, "one envelope of {n} entries");
        out.push(Pair {
            envelope: envelopes.swap_remove(matching[0]),
            detail,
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

/// The provisional mapping this calibration replaced, for comparison: linear heights of each
/// entry's or window's largest peak, and whiteness `round(7 · high / (low + mid + high))`.
mod old {
    use super::Envelope;

    fn height(peak: f32, max: u8) -> u8 {
        (peak * f32::from(max)).round() as u8
    }

    fn whiteness(low: f32, mid: f32, high: f32) -> u8 {
        let sum = low + mid + high;
        if sum > 0.0 { height(high / sum, 7) } else { 5 }
    }

    fn windows(n: usize, count: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        (0..count).map(move |j| j * n / count..(j + 1) * n / count)
    }

    fn max_peak(envelope: &Envelope, window: std::ops::Range<usize>) -> f32 {
        envelope.peak()[window].iter().copied().fold(0.0, f32::max)
    }

    fn window_whiteness(envelope: &Envelope, window: std::ops::Range<usize>) -> u8 {
        let bands = envelope.bands().expect("bands");
        let sum = |band: &[f32]| band[window.clone()].iter().sum::<f32>();
        whiteness(sum(&bands.low), sum(&bands.mid), sum(&bands.high))
    }

    pub fn detail_heights(envelope: &Envelope) -> Vec<u8> {
        envelope.peak().iter().map(|&p| height(p, 31)).collect()
    }

    pub fn detail_whitenesses(envelope: &Envelope) -> Vec<u8> {
        (0..envelope.peak().len())
            .map(|i| window_whiteness(envelope, i..i + 1))
            .collect()
    }

    // The hw1 tracks are all longer than 400 entries, so no window is empty.
    pub fn preview_heights(envelope: &Envelope, count: usize, max: u8) -> Vec<u8> {
        windows(envelope.peak().len(), count)
            .map(|w| height(max_peak(envelope, w), max))
            .collect()
    }

    pub fn preview_whitenesses(envelope: &Envelope) -> Vec<u8> {
        windows(envelope.peak().len(), 400)
            .map(|w| window_whiteness(envelope, w))
            .collect()
    }
}

/// One compared quantity: its name, the old and the library's metrics, and the library's
/// bounds `(largest MAE, smallest exact %, smallest within ±1 %)`.
struct Row {
    name: &'static str,
    old: Metrics,
    new: Metrics,
    bounds: (f64, f64, f64),
}

/// Acceptance test for the calibrated mapping (ADR-021): over the 6 hw1 tracks, each mapped
/// quantity has a lower MAE than the provisional mapping and stays within bounds just past
/// the calibrated values, so a regression fails. Prints counts and metrics only.
#[test]
fn mapped_waveforms_match_rekordboxs() {
    let Some(pairs) = pairs() else {
        return;
    };
    assert_eq!(pairs.len(), 6, "hw1 tracks matched with an envelope");

    let mut m = [Metrics::default(); 14];
    for p in &pairs {
        let e = &p.envelope;
        let flat = Envelope::new(e.peak().to_vec(), None).expect("valid");
        let detail = WaveformDetail::from_envelope(e);
        let preview = WaveformPreview::from_envelope(e);
        let tiny = TinyWaveformPreview::from_envelope(e);
        let flat_preview = WaveformPreview::from_envelope(&flat);
        let flat_tiny = TinyWaveformPreview::from_envelope(&flat);
        let rb = (&p.detail, &p.preview, &p.tiny);

        m[0].add(old::detail_heights(e).into_iter(), rb.0.heights());
        m[1].add(detail.heights(), rb.0.heights());
        m[2].add(old::detail_whitenesses(e).into_iter(), rb.0.whitenesses());
        m[3].add(detail.whitenesses(), rb.0.whitenesses());
        m[4].add(old::preview_heights(e, 400, 31).into_iter(), rb.1.heights());
        m[5].add(preview.heights(), rb.1.heights());
        m[6].add(old::preview_whitenesses(e).into_iter(), rb.1.whitenesses());
        m[7].add(preview.whitenesses(), rb.1.whitenesses());
        m[8].add(old::preview_heights(e, 100, 15).into_iter(), rb.2.heights());
        m[9].add(tiny.heights(), rb.2.heights());
        // Without bands, the old mapping was the same.
        m[10].add(old::preview_heights(e, 400, 31).into_iter(), rb.1.heights());
        m[11].add(flat_preview.heights(), rb.1.heights());
        m[12].add(old::preview_heights(e, 100, 15).into_iter(), rb.2.heights());
        m[13].add(flat_tiny.heights(), rb.2.heights());
    }
    let rows = [
        Row {
            name: "PWV3 height",
            old: m[0],
            new: m[1],
            bounds: (1.70, 32.5, 62.0),
        },
        Row {
            name: "PWV3 whiteness",
            old: m[2],
            new: m[3],
            bounds: (0.61, 50.8, 90.4),
        },
        Row {
            name: "PWAV height",
            old: m[4],
            new: m[5],
            bounds: (1.84, 21.0, 51.0),
        },
        Row {
            name: "PWAV whiteness",
            old: m[6],
            new: m[7],
            bounds: (1.20, 34.2, 55.3),
        },
        Row {
            name: "PWV2 height",
            old: m[8],
            new: m[9],
            bounds: (1.22, 27.0, 74.5),
        },
        Row {
            name: "PWAV h, no bands",
            old: m[10],
            new: m[11],
            bounds: (2.98, 17.5, 37.5),
        },
        Row {
            name: "PWV2 h, no bands",
            old: m[12],
            new: m[13],
            bounds: (1.72, 23.5, 55.0),
        },
    ];

    eprintln!(
        "{} tracks; mapped against rekordbox, old -> calibrated:",
        pairs.len()
    );
    for r in &rows {
        eprintln!(
            "  {:17} n {:6}  MAE {:.3} -> {:.3}  exact {:5.1}% -> {:5.1}%  within ±1 {:5.1}% -> {:5.1}%",
            r.name,
            r.new.count,
            r.old.mae(),
            r.new.mae(),
            r.old.exact_pct(),
            r.new.exact_pct(),
            r.old.within_one_pct(),
            r.new.within_one_pct()
        );
    }
    let failures: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            let (mae, exact, within) = r.bounds;
            let ok = r.new.mae() < r.old.mae()
                && r.new.mae() <= mae
                && r.new.exact_pct() >= exact
                && r.new.within_one_pct() >= within;
            (!ok).then(|| {
                format!(
                    "{}: MAE {:.3} (old {:.3}, bound {mae}), exact {:.1}% (bound {exact}), \
                     within ±1 {:.1}% (bound {within})",
                    r.name,
                    r.new.mae(),
                    r.old.mae(),
                    r.new.exact_pct(),
                    r.new.within_one_pct(),
                )
            })
        })
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
