# ADR-021: Waveform envelope input

## Status

Accepted. The value mapping is calibrated on 6 tracks (see Mapping). Amends ADR-018 and
ADR-020, which deferred the envelope.

## Context

Since run B5 every waveform we write is a flat placeholder: PWAV and PWV2 in the `.DAT`,
PWV3 in the `.EXT`. MDMA will serve waveform data (its ADR-036) but doesn't yet. The user
decided cdj-media keeps its boundary and does no audio analysis, so the library takes the
envelope as input and waits for MDMA to provide it.

What we asked MDMA to serve (2026-11-20):
- 150 entries per second over the whole track;
- per entry, a linear 0..1 full-band `peak` and optional `low`/`mid`/`high` band peaks;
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
  - height = `round(28 · peak^2.5)`, so 0 to 28;
  - whiteness = `round(12.5 · share − 4.5)`, clamped to 0..=7. It is 7 when the bands sum
    to 0 (rekordbox writes silence as `0xe0`), and 5 without bands (rekordbox's modal
    overview whiteness).
- **PWAV** (400 columns): column j covers entries `[j·n/400, (j+1)·n/400)` in integer
  arithmetic.
  - Height = `round(1.35 · dB + 29.5)` of the window's **low band**, clamped to 2..=31.
    Without bands it is `round(2.15 · dB + 27)` of the window's peaks. A window of rms 0
    has the floor height 2.
  - Whiteness is 5 below height 7 (quiet). Otherwise it is `round(1 + 2 · share)` of the
    window's summed bands, so 1 to 3, or 2 without bands. Silence is therefore `0xa2`, which
    is rekordbox's silent PWAV.
- **PWV2** (100 columns): the same windows over 100 columns. Height =
  `round(0.4 · dB + 16.5)` of the low band, or `round(0.55 · dB + 15.5)` of the peaks
  without bands, clamped to 1..=15. Silence is 1, which is rekordbox's silent PWV2. It has
  no whiteness bits.
- **Short tracks:** if a track has fewer entries than columns, empty windows take the
  previous column's value. Leading empty windows are byte 0, which affects only tracks
  under about 2.7 s.

How rekordbox's values compare with the mapped ones over the 6 tracks
(`tests/waveform_calibration_local.rs`, which asserts bounds just past these values):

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

- **Calibration:** done on the 6 hw1 tracks (see Mapping). 6 tracks are a small sample. A
  wider set of envelopes, for example from the old stick's tracks, could refine the
  constants, and `tests/waveform_calibration_local.rs` guards against regressions. The
  bounds are just past the achieved values, so any change to a constant has to re-pin them.
- **Low band dependence:** the preview heights use the low band when bands are given.
  Without bands they fall back to the peaks, which fits rekordbox worse (see the table).
- **Rounding:** `f32::round`, so halves round away from zero.
- **The MDMA example** gains an envelope source once the endpoint exists. Until then it keeps
  `Flat`.
