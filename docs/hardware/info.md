# Hardware runs D to M: waveforms, collisions, and the empty INFO screen

**Dates:** 2026-12-07 and 08. **Player:** CDJ-2000NXS (firmware 1.44). **Stick:**
`CDJ_RB_HW1`. Every run is copied back to `local-fixtures/hw-runs/<run>-nxs/` before the
stick is wiped.

## The cold-start rule

**The NXS caches track info and artwork in memory until it's powered off.** A stick that
can't supply INFO shows the cached INFO and artwork for any track the player has already
seen from a working stick. A restart clears the cache. So only runs that start cold count:
power off with no stick in, then insert the stick.

Runs F to I, and the second D run, followed a working stick without a restart. Their
"works" results are cache hits and prove nothing. The table below marks which runs count.

## Image D: a stick built entirely by cdj-media

D was built by `examples/mdma_export.rs` (develop `b61d402`):
- 7 tracks: the 6 hw1 tracks plus "Collision 378876", whose path hashes to track 1's
  analysis folder;
- artwork at 80, 80, 240, 240 and 700 px on tracks 1–5;
- MDMA's waveform envelopes, mapped by the calibrated ADR-021 mapping.

Results:
- **Waveforms:** they look better than the uncalibrated mapping on MDMA's own 0.1.0 stick,
  and vary like rekordbox's.
- **Collision (ADR-019):** "Collision 378876" shows only its own memory cue at 0:30, and track
  1 keeps its 3 hot cues and 10 memory cues. The `ANLZ0001` files in the shared folder work.
- **INFO:** empty on every track. **Artwork:** shown at no size.

MDMA's first production stick (34 tracks, cdj-media 0.1.0, `mdma-ronas-nxs`) showed the
same thing: no INFO and no artwork.

## Bisection

| Run | What's on the stick | Cold? | INFO | Artwork |
|---|---|---|---|---|
| D | ours | yes | no | no |
| E | rekordbox's `export.pdb`, `exportExt.pdb`, its analysis files; our JPEGs and audio at rekordbox's paths | yes | yes | yes |
| F | E without `exportExt.pdb`, plus `_m` copies of covers 3–5 | no | yes | yes |
| G | rekordbox's content written by our writer (V0's pdb) | no | yes | yes |
| H | G, with our analysis files on tracks 1, 2 and 6, and play count 0 on tracks 4 and 5 | no | yes | yes |
| I | D, with older analysis dates on 2 tracks and album artists on 2 albums | no | yes | yes |
| D again | D | no, then a restart | yes, then no | — |
| G again | G | yes, and again after a restart | no | — |
| K | rekordbox's `export.pdb` with track `unknown2` = id on tracks 4 and 5, no `exportExt.pdb` | yes | yes | yes |
| L | rekordbox's `export.pdb` with the table 19 row hidden, and our default string slots 2–4 on tracks 4 and 5 | yes | **no** | yes |
| M | ours, with the table 19 row (ADR-022) | yes | **yes** | **yes** |

## What this settles

- **Table 19 is required.** It holds one row: track count, creation date, `"1000"`.
  - Without the present row (L), the NXS shows no INFO on any track.
  - Without a table 19 data page at all (D, G), it shows no artwork either. In L, the data
    page was still there with the row marked deleted, and artwork showed.
- **Not needed:** `exportExt.pdb` (K), rekordbox's track `unknown2` (K), and its string slots
  2–4 (L).
- **Artwork:** the NXS shows the JPEG at the same size when browsing and in the playing
  view, with a black frame in the playing view. Copying a cover to `a<id>_m.jpg` changed
  nothing (F, not cold). The size to ask MDMA for is still open: we need a listing of a
  rekordbox stick's `PIONEER/Artwork/`.
- **Keys:** the NXS shows the key string as stored. rekordbox's stick shows standard
  notation; MDMA will send the user's chosen notation (Camelot by default).
