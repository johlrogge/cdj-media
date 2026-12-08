# ADR-021: Waveform envelope input

## Status

Accepted. The value mapping is calibrated on 6 tracks, rechecked on 85 (0.1.2) and refitted
on 92 mono-sum envelopes (0.2.0). Amends ADR-018 and ADR-020, which deferred the envelope.

## Context

Since run B5 every waveform we write is a flat placeholder: PWAV and PWV2 in the `.DAT`,
PWV3 in the `.EXT`. MDMA will serve waveform data (its ADR-036) but doesn't yet. The user
decided cdj-media keeps its boundary and does no audio analysis, so the library takes the
envelope as input and waits for MDMA to provide it.

What we asked MDMA to serve (2026-11-20):
- 150 entries per second over the whole track;
- per entry, a linear 0..1 full-band `peak` and optional `low`/`mid`/`high` band peaks,
  all of the **mono sum `(L+R)/2`** of the channels (amended 2026-12-08, 0.2.0; before, the
  peaks were of the louder channel, see "Mono-sum envelope");
- `ceil(frames·150/rate)` entries, which is exactly rekordbox's PWV3 count (ADR-020).

## Decision

### The input

`Waveform::Envelope(Envelope)` joins `Flat` and `Previews`, where:

    Envelope { peak: Vec<f32>, bands: Option<Bands> }
    Bands { low: Vec<f32>, mid: Vec<f32>, high: Vec<f32> }

The rate is fixed at 150 per second, so it isn't a field.

Both are refused with `ValueOutOfRange`, at different points:
- `Envelope::new` refuses band lengths that differ from `peak`'s, and any value outside
  0..=1 or NaN. The fields are private, so an invalid envelope can't exist.
- `add_track` refuses an envelope whose length isn't the track's PWV3 count,
  `ceil(frames·150/rate)` of `NewTrack::frames` and `sample_rate`, before anything changes.
  (Amended, issue #2: it was `ceil(ms·3/20)` of a length in whole ms, which refused a
  correct envelope for about 1 track in 10.)

### Mapping (calibrated)

Calibrated against rekordbox's own PWV3, PWAV and PWV2 of the 6 rekordbox-hw1 tracks,
using MDMA's envelopes of the same audio (local fixtures; each envelope matched to its
track by PWV3 length, with alignment best at lag 0). Below, `share` is
`(mid + high) / (low + mid + high)`, and dB is `20 · log10` of the root mean square of a
window's values. The parameters are named constants in `src/anlz/envelope.rs`.

- **PWV3** (150/s, one entry per entry):
  - height = `min(round(33 · peak^2.1), 31)` (0.2.0; before: `round(28 · peak^2.5)`, so 0
    to 28);
  - whiteness = `round(10 · share − 2.25)` (0.2.0; before: `12.5 · share − 4.5`), clamped
    to 0..=7. It is 7 when the bands sum
    to 0 (rekordbox writes silence as `0xe0`), and 5 without bands (rekordbox's modal
    overview whiteness).
- **PWAV** (400 columns): column j covers entries `[j·n/400, (j+1)·n/400)` in integer
  arithmetic.
  - Height = `round(1.25 · dB + 29.5)` of the window's **low band**, clamped to 2..=31.
    Without bands it is `round(1.85 · dB + 29)` of the window's peaks. A window of rms 0
    has the floor height 2. (Before 0.2.0: `1.35 · dB + 29.5` and `2.15 · dB + 27`.)
  - Whiteness (**amended 2026-12-08, 0.1.2**, see "Recalibration on 85 tracks"): 5 below
    height 5, 4 below height 11. Otherwise it is a step of the window's **high-band share**
    `high / (low + mid + high)` of the summed bands: 0 below 0.08, 2 below 0.17, else 3.
    Without bands it is 2 at height 11 or more. Silence is therefore still `0xa2`,
    rekordbox's silent PWAV. (Before 0.1.2: 5 below height 7, otherwise
    `round(1 + 2 · share)`.)
- **PWV2** (100 columns): the same windows over 100 columns. Height =
  `round(0.5 · dB + 17.5)` of the low band (0.1.2; before: `0.4 · dB + 16.5`), or
  `round(0.75 · dB + 18)` of the peaks without bands (0.2.0; before: `0.55 · dB + 15.5`),
  clamped to 1..=15. Silence is 1, which is rekordbox's silent PWV2. It has
  no whiteness bits.
- **Short tracks:** if a track has fewer entries than columns, empty windows take the
  previous column's value. Leading empty windows are byte 0, which affects only tracks
  under about 2.7 s.

How rekordbox's values compared with the mapped ones over the original 6 tracks, at the
first calibration (0.1.1). The test now asserts the 85-track bounds instead; see
"Recalibration on 85 tracks":

| quantity             | values  | MAE old → new | exact old → new | within ±1 old → new |
|----------------------|---------|---------------|-----------------|---------------------|
| PWV3 height          | 331,490 | 8.19 → 1.69   | 3.5% → 32.7%    | 6.9% → 62.2%        |
| PWV3 whiteness       | 331,490 | 2.23 → 0.61   | 19.2% → 51.0%   | 42.7% → 90.6%       |
| PWAV height          | 2,400   | 12.35 → 1.84  | 0.3% → 21.3%    | 1.5% → 51.2%        |
| PWAV whiteness       | 2,400   | 1.75 → 1.20   | 6.5% → 34.4%    | 57.5% → 55.5%       |
| PWV2 height          | 600     | 2.26 → 1.22   | 34.0% → 27.3%   | 48.8% → 74.7%       |
| PWAV height, no bands| 2,400   | 12.35 → 2.97  | 0.3% → 17.7%    | 1.5% → 37.7%        |
| PWV2 height, no bands| 600     | 2.26 → 1.71   | 34.0% → 24.2%   | 48.8% → 55.2%       |

What the measurements showed:
- **PWV3** follows the peak. The power curve beats linear-with-offset (MAE about 2.0) and
  dB-linear (about 2.3). The best monotone step function of the peak would reach 1.63.
- **PWAV and PWV2 heights** follow the low band, not the full-band peak. Over a column's
  window, the rms of the low band explains them best. The best monotone step function of
  the low band's rms reaches about 1.5 (PWAV) and 1.0 (PWV2); of the window's max peak,
  2.9 and 1.6. rekordbox's previews aren't a reduction of its own PWV3 either: the best
  linear fit from its PWV3 heights has MAE 2.2.
- **PWAV whiteness** depends mostly on loudness: quiet columns are 4 or 5, loud ones 0 to 3.
  The band share adds little (MAE 1.23 for quiet 5 / loud 2 alone). Its within ±1 is
  slightly below the old rule's.

### Recalibration on 85 tracks (2026-12-08, 0.1.2)

The 6-track fit was checked against 85 distinct tracks, deduplicated by MDMA's audio hash.
Each MDMA envelope was paired with rekordbox's analysis of the same audio by PWV3 length
(±1) and by shape (correlation ≥ 0.9 between rekordbox's PWV3 heights and `28 · peak^2.5`).
The sets, all local fixtures:
- hw1: 5 tracks;
- ronas-set: 4;
- cdj-media-calib (a partial rekordbox export): 15;
- november-vibe against the long-lived stick: 61.

Results, fitted on 4/5 of the tracks and tested on the held-out fifth, 5 folds:
- **PWAV height:** the 6-track constants stay. Every fold's grid search chose 1.35 and 29.5;
  MAE 1.92 over the 85 tracks (hw1 1.67, ronas 3.15, calib 2.23, november-vibe 1.79). Adding
  mid, high, MDMA's `rms`, or per-track loudness to a robust linear model didn't beat it.
- **PWAV whiteness:** for loud columns, rekordbox's whiteness follows the high-band share in
  steps: share < 0.05 is whiteness 0 in 80% of columns, around 0.10–0.15 mostly 0 or 2, above
  0.17 mostly 3. Quiet columns are 4 or 5, and 1 is rare. The old linear rule put 80% of
  columns at 2 (rekordbox: 27% at 0, 20% at 2, 23% at 3). The step rule gives 13%, 39% and 28%,
  with MAE 1.19 → 1.08 (cross-validated) and 1.04 fitted on all 85.
- **PWV2 height:** `0.5 · dB + 17.5`, MAE 1.30 → 1.27.

### Mono-sum envelope (2026-12-08, 0.2.0)

On the CDJs, MDMA's large waveform stood visibly taller than rekordbox's on loud, wide-stereo
tracks. The PWV3 height MAE of 1.81 was mostly that. MDMA added `peak_mono`, the peak of
`(L+R)/2` per window, to the 16 cdj-media-calib envelopes. Against rekordbox's PWV3 it gave
MAE 0.28, against 1.64 for the louder channel's peak. rekordbox draws the mono sum.

MDMA then computed peak, low, mid and high from the mono sum (rms unchanged) for all four
sets, marked `"mix": "mono-sum"` in its JSON. We refitted every constant with 5-fold
cross-validation on 92 distinct tracks: hw1 6, ronas-set 4, cdj-media-calib 16 (now a
complete rekordbox export) and november-vibe 66. Pairing correlates with the new PWV3
height. Every fold chose the same PWV3 parameters.

| quantity        | 0.1.2 constants, loudest channel | 0.2.0 constants, mono sum (CV) |
|-----------------|----------------------------------|--------------------------------|
| PWV3 height     | 1.81                             | 0.36                           |
| PWV3 whiteness  | 0.60                             | 0.47                           |
| PWAV height     | 1.92                             | 1.88                           |
| PWAV whiteness  | 1.04                             | 1.04 (steps unchanged)         |
| PWV2 height     | 1.24                             | 1.23 (constants unchanged)     |

- The large waveform now matches rekordbox to within ±1 in 97% of entries.
- The overviews follow the low band's rms. Mono summing changes that rms little, so they gain
  little. Their remaining error is largest on the ronas-set (PWAV height 3.1), and its cause is
  still open.
- The no-bands curves were refitted on the mono peaks: PWAV `1.85 · dB + 29`, PWV2
  `0.75 · dB + 18`.
- Envelopes of the louder channel map too high with these constants. This is a semantic change
  of the input, hence 0.2.0. MDMA switches its analyser to mono-sum when it moves to 0.2.0.

The mapping lives in `anlz` as pure functions from `Envelope` to the three waveform types,
so the mapping can be tested without the builder.

## Why

- **Linear peaks:** linear 0..1 peaks keep MDMA free of Pioneer specifics. cdj-media owns the
  Pioneer encoding, and can recalibrate without changing MDMA.
- **One input:** a single 150/s envelope covers all three tags, and later PWV5, PWV4 and the
  CDJ-3000's 3-band data.

## Alternatives considered

- **Analysing audio in the library or in an example:** declined by the user. It stays MDMA's
  job.
- **Accepting other rates and resampling:** that adds a resampling policy for no current
  caller.

## Consequences

- **Calibration:** first done on the 6 hw1 tracks, then checked and refined on 85 tracks
  (0.1.2), then refitted on 92 mono-sum envelopes (0.2.0). `tests/waveform_calibration_local.rs`
  pairs the four local fixture sets and asserts per-set and overall bounds just past the
  achieved values: over the 92 tracks, MAE is about 0.36 for PWV3 height, 0.47 for PWV3
  whiteness, 1.87 for PWAV height, 1.04 for PWAV whiteness and 1.23 for PWV2 height. Any change to a constant has to re-pin them. On the 6 hw1 tracks alone
  the 0.1.2 whiteness and PWV2 rules are slightly worse than the 0.1.1 rules; across all 85
  they're better.
- **Low band dependence:** the preview heights use the low band when bands are given.
  Without bands they fall back to the peaks, which fits rekordbox worse (see the table).
- **Rounding:** `f32::round`, so halves round away from zero.
- **The MDMA example** gains an envelope source once the endpoint exists. Until then it keeps
  `Flat`.
