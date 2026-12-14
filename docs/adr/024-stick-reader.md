# ADR-024: Read a stick in music terms (`stick`)

## Status

Accepted (2026-12-14). Issue #8, phase 2 (0.4.0). Builds on ADR-023 (My Tags) and the
`Database` model (ADR-009, ADR-016).

## Context

MDMA imports rekordbox and CDJ sticks and wants "everything on the stick that describes the
music". The user's rule: **cdj-media answers in music terms** (this track's title, cover, cues,
tags, grid), and the storage format stays its own business. Today MDMA has to:
- resolve ids itself, through `Database`;
- know where artwork and ANLZ files live;
- read `exportExt.pdb` separately.

MDMA's stated needs (2026-12-14):
1. **The audio file's size in bytes, as the pdb records it.** MDMA uses it as a cheap check:
   only same-size files get hashed.
2. Duration, sample rate, bit rate and bit depth.
3. Date added, analysis date, play count, rating, composer, remixer, original artist,
   lyricist, mix name, ISRC, message and release date.
4. The playlist tree with folder names (to identify a playlist by its folder path) and the
   entry order within each playlist.
5. Cues and loops in music terms, the beat grid, and later phrase or song structure.

MDMA prefers `Option` over an empty string wherever the two can be told apart. Reading audio
stays MDMA's job, given the path.

The library is bytes in, bytes out. Its only filesystem use is `Export::write_to`.

## Decision

### Where file access goes: `StickSource`

```rust
pub trait StickSource {
    /// The bytes of the file at `path`; `Ok(None)` when there is no such file.
    fn read(&self, path: &StickPath) -> std::io::Result<Option<Vec<u8>>>;
}
```

- **Implementations:**
  - `&T` and `Box<T>`;
  - `BTreeMap<StickPath, Vec<u8>>`, for hand-built sticks;
  - `export::Export`, so `ExportBuilder` can build a stick that is read back in memory;
  - `DirectorySource::new(root)` over `std::fs`, where NotFound becomes `Ok(None)`.
- The trait is **synchronous**, like the rest of the crate.
- **No audio goes through the source.** It reads only `PIONEER/` files. Audio stays the
  caller's job.
- **Case:** `DirectorySource` looks paths up exactly as given. That suits a vfat mount; a
  stick copied to a case-sensitive filesystem must keep its case.
- The source is the transport boundary, so prodj can implement it over NFS without
  networking in this crate.

### The reader: `Stick`

```rust
impl<S: StickSource> Stick<S> {
    pub fn open(source: S) -> Result<Self, ReadError>; // export.pdb required, exportExt.pdb optional
    pub fn tracks(&self) -> impl ExactSizeIterator<Item = TrackInfo> + '_;
    pub fn track(&self, id: TrackId) -> Option<TrackInfo>;
    pub fn playlists(&self) -> Vec<PlaylistNode>;
    pub fn artwork(&self, id: TrackId) -> Result<Option<Artwork>, ReadError>;
    pub fn analysis(&self, id: TrackId) -> Result<Option<TrackAnalysis>, ReadError>;
    pub fn issues(&self) -> &[Issue];
    pub fn database(&self) -> &Database;          // the low-level API stays reachable
    pub fn ext_database(&self) -> &ExtDatabase;
    pub fn source(&self) -> &S;
}
```

- **`TrackInfo`** is owned, has public fields, is `#[non_exhaustive]`, and is built on demand
  from `Database`. Its fields:
  - **Names**, all `Option<String>`, `None` when the field is empty, not set or dangling:
    title, artist, album, album artist, original artist, remixer, composer, lyricist,
    label and mix name.
  - **Classification:**
    - genre, and key (as stored);
    - colour (`TrackColor { label: ColorLabel, name }`, where `ColorLabel` is Pink … Purple or
      `Other(u16)`);
    - rating, with 0 meaning unrated;
    - `my_tags: Vec<MyTagName>`, in rekordbox's order.
  - **Dates and numbers:**
    - year (`Option`), release date (`Option<String>`, as stored);
    - date added and analysis date (`Option<ExportDate>`, through a new `ExportDate::parse`);
    - track and disc number (`Option`, 0 → `None`), play count;
    - tempo (`Option<Bpm>`, 0 → `None`), `duration_secs` (whole seconds, as stored).
  - **Free text and ids:** comment, message and ISRC, each `Option<String>`.
  - **The audio file:** `AudioFile { path: Option<StickPath>, format: FileType, file_size: u32,
    sample_rate, bitrate, sample_depth }`, named as in `NewTrack`. These are the pdb's values.
    MDMA uses `file_size` as its candidate check.
  - `id: TrackId` is an opaque handle that joins playlists, and later history, to tracks.
- **Left out of `TrackInfo`:** analysis path, artwork id and path, and the publish/autoload
  flags. They stay reachable through `database()`.
- **The audio path is the one deliberate exception to "no paths"**, because MDMA must read
  the audio itself.
- **Playlists** are a tree:
  - `PlaylistNode { id: PlaylistId, name, kind }`, where `kind` is
    `PlaylistKind::Folder(children)` or `PlaylistKind::Playlist(tracks)`. Both types are
    `#[non_exhaustive]` and have constructors. The id tells apart sibling playlists that share
    a name, and joins to `database()`;
  - sibling order and entry order follow rekordbox's;
  - a folder path such as `Sets/2026/Warm` is the chain of names.
- **Artwork** returns `Artwork { bytes, format: ImageFormat, variant }`.
  - Resolution happens inside the library: track → artwork row → path → the `_m` file
    first (`Large`), then the row's own file (`Standard`).
  - rekordbox writes `c{id}.jpg` (80 px) and `c{id}_m.jpg` (240 px), with `_m` before the
    extension.
  - The format comes from a magic-byte sniff only (JPEG or PNG). There is no image
    decoding and no pixel dimensions: VISION excludes image processing.
- **Analysis** returns `TrackAnalysis { beat_grid, hot_cues: Vec<HotCue>, memory_cues:
  Vec<MemoryCue> }`.
  - `HotCue { slot, span }` and `MemoryCue { span }` are `#[non_exhaustive]`, not `Copy`, so
    0.5.0 can add names and colours.
  - **Finding the `.DAT`:** use the analysis path from slot 14 if its PPTH names the track's
    file. Otherwise try `ANLZ0000`, `ANLZ0001`, … in the hashed folder (ADR-019) until one
    is missing, and take the first whose PPTH matches. That covers collisions and files
    written by a player.
  - **When no file names the track, the error is:**
    1. slot 14's own error, naming its path: `BadPath`, `Missing`, `Decode`, or `OtherTrack`
       (the file exists but belongs to another track);
    2. otherwise the first numbered file that fails to decode.

    An I/O error is returned immediately.
  - **Cue names and colours (`.EXT` PCO2, issue #7) and phrases (PSSI)** come in 0.5.0, as
    new optional fields.

### Error policy: lenient for the stick, precise for each item

- **`open` fails only when there is no usable library:**
  - `export.pdb` is missing, unreadable or doesn't decode;
  - two records have the same id.
- **Everything else is recorded in `issues()`:**
  - dangling references;
  - tags that point at a missing category, or links that name a track missing from
    `export.pdb`;
  - an `exportExt.pdb` that doesn't decode (My Tags are then empty, and the failure is
    reported);
  - playlist-tree nodes the walk from the root never reaches (`UnreachablePlaylist`), such
    as parent loops or children of a playlist;
  - track file paths that aren't valid stick paths (`BadAudioPath`), whose `audio.path`
    is then `None`.
- `Issue` implements `Display`. Its struct variants are `#[non_exhaustive]`.
- **A missing `exportExt.pdb` is not an issue:** older exports don't have one.
- **Per-track reads return `Result<Option<T>, ReadError>`:**
  - `Ok(None)`: the track has none;
  - `Err`: something was referenced but couldn't be read.
  - Every `ReadError` names the stick path it concerns.

### Module placement

- **`stick`** is a new top-level module. It depends on `pdb`, `pdb::ext`, `anlz` and `layout`.
  It also depends on `export`, for `impl StickSource for Export` and the shared value types
  `ExportDate` and `MyTagName`.
- `Database` is not extended with music-level views: it stays the per-file model.

## Why

- **The trait,** rather than bytes per file: the caller doesn't have to know which files exist
  (artwork variants, ANLZ folders), which is the point of the user's rule.
- **`TrackInfo` mirrors `NewTrack`,** so building a stick and reading it back can be checked
  field by field.
- **Lenient opening:** real sticks carry dangling references and missing files. One bad item
  must not hide the rest.

## Alternatives considered

- **Extending `Database` with resolved views:** rejected. It mixes files and puts I/O into a
  per-file model.
- **Returning pixel dimensions:** rejected. It edges into image processing, and MDMA has image
  libraries.

## Consequences

- **Release:** a minor release, 0.4.0. The low-level API is unchanged.
- **Tests:**
  - in memory: build with `ExportBuilder`, open the `Export` with `Stick`, and compare with
    `TrackInfo`;
  - map-based sticks for artwork variants, missing files, collisions and leniency;
  - local: open the rekordbox fixtures through `DirectorySource`.
