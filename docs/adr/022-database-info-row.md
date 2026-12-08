# ADR-022: Write the table 19 row (database info)

## Status

Accepted. Amends ADR-017, which left table 19 empty "until the hardware test decides".

## Context

Sticks built by cdj-media play on the CDJ-2000NXS, but the INFO screen is empty and
artwork doesn't show. The same JPEGs show with rekordbox's own `export.pdb`.

**The NXS caches track info in memory until it's powered off.** A broken stick inserted after
a working one shows the cached INFO and artwork for tracks the player has seen. Only
cold-start runs count (power off with no stick in, then insert). Runs E to L, 2026-12-07/08,
`local-fixtures/hw-runs/`, `docs/hardware/`.

Cold-start results:

| Image | export.pdb | INFO | Artwork |
|---|---|---|---|
| D | ours (ExportBuilder) | no | no |
| E | rekordbox's, with `exportExt.pdb` | yes | yes |
| G | rekordbox's content written by our writer (V0), no `exportExt.pdb` | no | — |
| K | rekordbox's, no `exportExt.pdb`, track `unknown2` = id on 2 tracks | yes | yes |
| L | rekordbox's, table 19 row hidden, our default string slots 2–4 on 2 tracks | **no** | yes |

So `exportExt.pdb`, track `unknown2` and string slots 2–4 don't matter (K, L). Hiding
rekordbox's one table 19 row removes INFO from every track (L).

**The row.** It's 40 bytes:
- u16 0x0280, then u16 `index_shift`;
- a u32 **track count**: 6 on the hw1 stick, 827 (0x33b) on the long-lived stick. The earlier
  versions of the row in the hw1 export (0 to 6) were rekordbox rewriting it as tracks were
  added;
- 4 zero bytes;
- the date the database was created, as a short ASCII string `YYYY-MM-DD`. The hw1 stick
  has its export date; the long-lived stick has the day its `rekordbox/` folder was created;
- two offset bytes, 0x19 and 0x1e, for the next two strings;
- the string `"1000"` (meaning unknown, the same on both sticks);
- an empty string.

## Decision

- **Database:** gains an optional creation date (`YYYY-MM-DD`). `from_pdb` reads it from the
  present table 19 row. `to_pdb` writes one row when the date is set: the database's track
  count, the date and `"1000"`, in rekordbox's layout. Without a date, table 19 stays empty,
  as before.
- **ExportBuilder:** always sets the date from its `ExportDate`, so every export has the row.
- **Track count:** always the database's own count at `to_pdb` time, never stored. A loaded
  row with a different count is written back with the true count.

## Consequences

- **Confirmed on hardware (run M, cold start):** a stick built entirely by the ExportBuilder
  with the row shows INFO and artwork on every track. The same image without the row (D)
  shows neither. Without a table 19 data page the NXS also drops artwork; with the page but
  the row deleted (L), it drops only INFO. See `docs/hardware/info.md`.
- **Footprint:** the row takes 40 heap bytes, as rekordbox's does. Every known row has a
  10-character date, so a longer row takes its own length rounded up to 4, which is untested.
- MDMA needs no change: the row comes from data cdj-media already has.
