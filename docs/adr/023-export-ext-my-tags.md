# ADR-023: Read and write My Tags (`exportExt.pdb`)

## Status

Accepted (2026-12-11). Issue #8. Phase 1 of the read-side plan; the music-level `Stick` reader
(phase 2) builds on it.

## Context

MDMA imports rekordbox and CDJ sticks and wants each track's rekordbox **My Tags**. rekordbox
6/7 exports keep them in `PIONEER/rekordbox/exportExt.pdb`. The file is in the same DeviceSQL
page format as `export.pdb`, and the raw layer (`Pdb::from_bytes`) already reads every
fixture. Its table types reuse the numbers 0–8 with other meanings (ADR-006: each database
has its own table enum). The CDJ-2000NXS doesn't need the file (ADR-022, run K).

### Findings (local fixtures: real-stick, rekordbox-hw1, rekordbox-ronas, rekordbox-calib16-dedup)

The header has 9 table pointers, types 0–8. Only types 3, 4 and 7 have rows.

**Type 3, tags and categories.** The same 24 rows appear in every rekordbox export, even
with no tagged track: 4 categories and 20 tags.

| bytes | field | meaning |
|---|---|---|
| 0..2 | `subtype` | 0x0680 |
| 2..4 | `index_shift` | 0x20 × the row's slot, as in `export.pdb` |
| 4..12 | `unknown1`, `unknown2` | 0 |
| 12..16 | `category` | the id of the tag's category; 0 for a category |
| 16..20 | `position` | the order within the category, or among the categories |
| 20..24 | `id` | categories: 1..4; tags: a 32-bit value that looks like a hash |
| 24..28 | `flags` | bytes `00 00 00 01` for a category, 0 for a tag |
| 28 | `unknown3` | 3 |
| 29 | offset | `u8` from the row start, of `name` |
| 30 | offset | `u8` from the row start, of `unknown4` |
| 31.. | `name` | DeviceSQL string |
| then | `unknown4` | DeviceSQL string, empty in every row |

**Type 4, links between tags and tracks.** Each row is 16 bytes: `u32 0`, `u32 track id` (an
`export.pdb` track), `u32 tag id`, `u32 3`.
- On real-stick, 914 present rows across 10 chained pages hold only **90 distinct
  (track, tag) pairs** over 32 tracks. Later pages repeat earlier pages' rows, and every link
  of a track repeats the same number of times. So the repeats look like whole copies of a
  track's tag set, not stale links.
- Every track id resolves in `export.pdb`, and every tag id in type 3.
- Of the other fixtures, hw1 has 1 link; ronas and calib16 have none.

**Type 7.** One row: `u16 0x0700`, then zeros, then a `u32` at offset 24, then `u8 3` and 5
string offsets, all of them pointing at empty strings. Meaning unknown.

## Decision

- **`pdb::ext`, a model of `exportExt.pdb` built like `Database`:**
  - `ExtTable { Tags (3), TrackTags (4), Unknown }`.
  - Lossless typed rows, `TagRow` and `TrackTagRow`, which keep every unknown field (ADR-002/004).
  - `TagId(NonZeroU32)`, opaque: ids are never ranks.
  - `ExtDatabase` holds categories, tags and per-track tag lists, all built from domain
    values. Its API: `from_pdb`, `to_pdb`, `categories()`, `tags_in(category)`,
    `tags_of(track)`, find-or-insert building, `tag_track` and `dangling_references`.
- **Reading is lenient:**
  - links are the **set** of distinct (track, tag) pairs, so repeated rows collapse;
  - a tag naming a missing category is reported, not refused;
  - links to tracks that aren't in `export.pdb` are left for the cross-file reader (phase 2)
    to report.
- **Order:** `tags_of(track)` is sorted by (category position, tag position).
- **Writing is strict and golden-master gated:** `to_pdb` refuses dangling references.
  - **Ids:** the builder allocates ids until rekordbox's id function is known, and documents
    that they are not rekordbox's.
  - **Table 7:** written verbatim from the fixture, like tables 17 and 18 of `export.pdb`.
  - **The gate:** rebuilding a fixture's tags through the public API must give rekordbox's
    rows, identical in every field except the tag ids. Until that passes, `exportExt.pdb`
    isn't wired into `ExportBuilder`.
- **`NewTrack::my_tags: Vec<MyTagName { category, name }>`:** once the gate passes, the export
  writes `exportExt.pdb` only if some track has a tag. Exports without tags stay byte-identical.
- **`NewTrack::message`:** joins the writer. `TrackFields` already has the slot.

### Writer findings (2026-12-14)

- **Heap footprint:** a tag row takes its length rounded up to 4, plus 8 bytes.
- **Write order:** rekordbox writes table 7 first, then 3, then 4.
  - Table 7's page has sequence 1, the tags page 2 and the links page 3.
  - The empty-candidate pages go to 7, 3 and 4 in that order.
  - The generic writer takes this from the schema (`WRITE_ORDER`, `FIRST_DATA_SEQUENCE`).
    `export.pdb` keeps its type order.
- **Rows** are written as each category followed by its tags, in position order, then each
  link once, by track.
- **Gate result:** hw1's file, rebuilt through the public API, is byte-identical to rekordbox's
  page for page once tag ids are mapped. The header `sequence` is the one exception: ours is the
  highest page sequence + 1, as in `export.pdb`. rekordbox's offset varies by export (+2 to +6),
  and the difference is accepted.
- **Edited files:** on real-stick, rekordbox rewrote rows in place (76 slots, 24 present), so row
  order and `index_shift` follow the edit history. The rows match as a set.

## Why

- MDMA wants to read tags now, and build tagged test sticks in memory. A test-only writer
  would drift from the reader, so the builder is the real writer.
- The set semantics for links follow what the fixture shows. It still has to be confirmed
  against rekordbox's UI for a few tracks.

## Alternatives considered

- **Extending `Database`:** that would mix two files and two table enums, so no.
- **A fake test format for MDMA:** proves nothing about real sticks, so no.

## Consequences

- `writer::write_pdb` is hard-wired to `ExportRow` and 20 tables. It has to be generalised over
  a crate-private schema before `to_pdb` can exist. A regression test keeps `export.pdb` output
  byte-identical.
- **Open:**
  - the tag id function. No common hash of the name matches: CRC32, FNV-1a, djb2, Adler-32 or
    ADR-019's path hash, over the name, "category/name" or "category" + name, in UTF-8 or
    UTF-16. The ids are probably random, as rekordbox's own database ids are;
  - table 7's meaning;
  - confirmation of the link set semantics.
