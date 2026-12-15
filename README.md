# cdj-media

Read and write Pioneer CDJ/rekordbox USB exports (`export.pdb`, ANLZ) without rekordbox.

**Status: 0.1.2.** Sticks built entirely by cdj-media load and play on the CDJ-2000 and
CDJ-2000NXS. They show:
- playlists, title, artist, album, key and BPM;
- the INFO screen and artwork;
- beat grids with bars, hot cues and memory cues;
- waveforms (overview, and the large waveform on the NXS).

The players re-analyse nothing. The API is young and may still change.

## Scope

This crate owns Pioneer's on-stick formats: DeviceSQL `export.pdb` pages, ANLZ tags
(`.DAT`/`.EXT`), Pioneer's encodings (waveform bytes, key table, string forms), and the
`PIONEER/` and `/Contents/Artist/Album` path layout.

It has no audio decoding, no analysis and no image processing. Callers supply beatgrids,
cues, waveform envelopes and JPEG artwork, and copy the audio files themselves.

## Usage

```rust
let mut builder = ExportBuilder::new(ExportDate::new(2026, 12, 8).unwrap());
let track = builder.add_track(NewTrack { /* tags, frames, grid, cues, waveform, artwork */ ..Default::default() })?;
let playlist = builder.add_playlist("Friday", None)?;
builder.add_to_playlist(playlist, track)?;
let export = builder.build()?;
export.write_to(stick_root)?; // export.pdb, ANLZ files, artwork; refuses to overwrite
// My Tags: NewTrack { my_tags: vec![MyTagName { category: "Genre".into(), name: "Techno".into() }], .. }
// adds exportExt.pdb; read one back with ExtDatabase::from_pdb.
for (track, path) in export.audio_destinations() { /* copy the audio to path.as_stick_path().under(stick_root) */ }
```

`examples/mdma_export.rs` builds a complete stick from an MDMA export, and is the working
reference.

### Reading a stick

`Stick` reads a stick in music terms (ADR-024). Files come through a `StickSource`: a mounted
stick (`DirectorySource`), an `Export` built in memory, a `BTreeMap<StickPath, Vec<u8>>`, or
your own transport.

```rust
let stick = Stick::open(DirectorySource::new(stick_root))?; // fails only without a usable export.pdb
for track in stick.tracks() {
    // TrackInfo: names as Option<String>, key, colour, My Tags, dates (StickDate: a date, or
    // the text as stored), tempo, duration_secs,
    // and track.audio: path, format, file_size (bytes), sample_rate, bitrate, sample_depth,
    // as the pdb records them (NewTrack's names).
    let artwork = stick.artwork(track.id)?;   // Option<Artwork>: the large `_m` image first
    let analysis = stick.analysis(track.id)?; // Option<TrackAnalysis>: beat_grid, hot_cues (HotCue),
                                              // memory_cues (MemoryCue), phrases (Option<Phrases>)
}
let tree = stick.playlists();  // PlaylistNode { id, name, kind: Folder(children) | Playlist(tracks) },
                               // in rekordbox's order; nothing is dropped: misplaced nodes are
                               // shown at the top level
let problems = stick.issues(); // in music terms: missing track details, moved playlists, missing
                               // playlist tracks, bad audio paths, ...; each one Displays, e.g.
                               // "playlist 'Sets/Warm' lists a track the stick doesn't have at position 3"
```

The analysis reads the track's `.DAT` and the `.EXT` beside it (ADR-025). From the `.EXT`'s
`PCO2` lists, cues gain names, colours (`CueColor` for hot cues, a colour row for memory
cues), quantized loop sizes, and hot cues D to H; without an `.EXT` they come from the `.DAT`
as before. An entry of a hot-cue list without a slot is a memory cue, listed after the memory
list's own. `phrases` is rekordbox's phrase analysis (`PSSI`): the mood, the lighting bank, and
each phrase's start beat, kind named for the mood (`Intro(1)`, `Up(3)`, `Verse(4)`, `Chorus(2)`,
…) and fill-in.

Audio is never read: `TrackInfo::audio.path` tells you where it is. The low-level
`Database` and `ExtDatabase` stay reachable through `stick.database()` and
`stick.ext_database()`.

## Reverse-engineering findings

What we learned beyond the published format references, from rekordbox exports and from
hardware runs on a CDJ-2000NXS (firmware 1.44) and a CDJ-2000. The details and evidence are
in `docs/adr/`, `docs/format-notes.md` and `docs/hardware/`.

### Testing on the players: the NXS caches track info

The CDJ-2000NXS keeps track info and artwork in memory until it's powered off. A stick that
can't supply INFO shows the cached INFO and artwork for any track the player saw on an earlier,
working stick. **Only a cold start counts:** power off with no stick in, then insert the stick.
Several of our early "works" results were cache hits (`docs/hardware/info.md`).

### The analysis folder is a hash of the audio path (ADR-019)

The NXS ignores a track row's analysis path. It computes the folder from the audio file's
stick path, and analyses the track itself if no `.DAT` is there. The function, recovered from
the data alone and matching all 843 analysis files on our fixtures:

    input: the audio path as in the track row (leading "/", no NUL), as UTF-16 code units
    h = 0;  for each unit c:  h = (h * 0x34F5501D + c) mod 2^32
    d2 = ((h * 0x93B6) mod 2^32) mod 200003
    d1 = bits 0, 2, 6, 7, 9, 13, 16 of d2, packed into bits 0..6
    folder = /PIONEER/USBANLZ/P{d1:03X}/{d2:08X}/

Paths that collide share the folder as `ANLZ0000`, `ANLZ0001`, …. On the NXS, each track
keeps its own cues (hardware run D).

### Table 19 is required for INFO and artwork (ADR-022)

`export.pdb` table 19 holds one 40-byte row:
- u16 0x0280, then an `index_shift`;
- a u32 **track count**;
- 4 zero bytes;
- the database's creation date as `YYYY-MM-DD`;
- two offset bytes, the string `"1000"`, and an empty string.

It's usually listed as "history". We found what it holds and that it matters by cold-start
bisection:
- without the row, the NXS shows no INFO screen on any track;
- without a table 19 data page at all, it also shows no artwork.

### What the NXS doesn't need

All tested from a cold start:
- `exportExt.pdb`;
- rekordbox's per-track `unknown2` at row offset 0x14 (the track id works);
- its numeric string slots 2–4 (defaults work);
- play counts.

The NXS writes back into `export.pdb`:
- it adds 2 to the header's `sequence` on every mount;
- it fills the history tables (11, 12) in place;
- it adds `LOG/`, `USBMNG.DAT` and `RBFLTR.DAT`.

### The large waveform needs `.EXT` (ADR-020)

The NXS draws its large waveform from PWV3 in `ANLZ0000.EXT`: tags `PPTH PWV3 PCOB PCOB`,
where rekordbox's `.EXT` PCOBs are always empty. The entry count is
`ceil(frames · 150 / sample_rate)`. So a track's length is best given as a sample-frame
count, from which the row's duration and every waveform length follow.

### Mapping a 150/s envelope to Pioneer's waveforms (ADR-021)

From a linear peak envelope at 150 entries per second, with low/mid/high bands (crossovers
200 Hz and 2.5 kHz), fitted to rekordbox's own output. rekordbox's waveforms follow the
**mono sum** `(L + R) / 2` of the channels, not the louder channel, so every peak and band
peak is of the mono sum over each 1/150 s window (since 0.2.0). Last recalibrated on 92
tracks with 5-fold cross-validation:
- **PWV3 (large):**
  - height = `min(round(33 · peak^2.1), 31)`;
  - whiteness = `round(10 · (mid+high)/sum − 2.25)`, within 0..7.
- **PWAV (overview, 400 columns):**
  - height = `round(1.25 · dB(rms of the low band) + 29.5)`, within 2..31 (without bands,
    `round(1.85 · dB(rms of the peaks) + 29)`);
  - whiteness steps on the high band's share of the column: 0 below 0.08, 2 below 0.17,
    else 3; 4 for columns below height 11 and 5 below height 5.
- **PWV2 (100 columns):** height = `round(0.5 · dB(rms of the low band) + 17.5)`, within
  1..15 (without bands, `round(0.75 · dB(rms of the peaks) + 18)`).

Mean errors against rekordbox are about 0.36 (PWV3 height), 0.47 (PWV3 whiteness), 1.9
(PWAV height), 1.0 (PWAV whiteness) and 1.2 (PWV2). rekordbox appears to apply a per-track
gain to the overview that a plain envelope doesn't explain.

### Smaller findings

- **Artwork:**
  - the path is `/PIONEER/Artwork/{id / 20 + 1:05}/a{id}.jpg`;
  - current rekordbox writes an 80×80 file plus a 240×240 `_m` copy (named `c{id}`);
  - the NXS shows a single baseline JPEG of any size we tried.
- **Header:** `unknown2` is 5 in fresh exports.
- **Fixed tables:** tables 17 and 18 hold fixed browse-menu rows.
- **Page flags:** bit 0x10 marks a data page that holds deleted rows (0x24 vs 0x34).
- **Beat grids:** the first beat in the grid is a downbeat, and the beats run back to the
  earliest one at or after 0 ms, as rekordbox writes them.
- **Track row:**
  - its tempo comes from the grid;
  - for tracks without a grid it can be set on its own, so the CDJ shows and sorts by BPM
    without drawing a grid.
- **Keys:** the player shows the key string as stored, Camelot or standard.

## References

- Format reference: Deep Symmetry's djl-analysis
  (<https://djl-analysis.deepsymmetry.org/rekordbox-export-analysis/>).
- rekordcrate (MIT) may be used as a dev-dependency to cross-check output.
- Code from GPL projects such as rbox is not copied.

## Roadmap

- **Phase 1** (CDJ-2000, CDJ-2000NXS): done, apart from MP3 (which needs a real PVBR
  index).
- **Next:**
  - reading the play history the players write back;
  - `.EXT` colour waveforms and cue colours for nexus2-era players;
  - then OneLibrary.

## Test fixtures

Unit tests use synthetic data. Local tests run against real sticks under `local-fixtures/`,
which is never committed and is skipped when missing. Fixtures are metadata and analysis
output exported by rekordbox from real tracks. Audio is never committed.

## License

MIT, see [LICENSE](LICENSE).
