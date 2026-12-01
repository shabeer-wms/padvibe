# Task 3b report: linear volumes to fader positions

## Approach
Registered a rusqlite scalar function `gain_to_position` (new `functions` feature on the pinned rusqlite) on the connection inside `v1_to_v2`, then two `UPDATE`s in the existing single transaction. Function: Integer/Real -> `cbrt` clamped to [0,1] (NaN -> 0, negative -> 0, >1 -> 1); NULL/non-numeric -> NULL (loader default 1.0). Own function rather than SQLite math functions because bundled SQLite may lack them.

## TDD
RED (`cargo test --test storage_migrate`, before implementation; failed: the two new conversion/clamp tests plus the two existing tests whose expectation was updated):
```
test fresh_folder_creates_v2_without_backup ... ok
test future_version_is_refused ... ok
test read_only_folder_reports_io_error ... ok
test groups_load_in_original_order_via_position ... ok
test null_and_invalid_columns_use_defaults ... FAILED
test pad_devices_reset_on_upgrade ... FAILED
test duplicate_pad_slots_are_deduped_on_migration ... ok
test migration_clamps_invalid_volumes ... FAILED
test migration_converts_linear_volume_to_fader_position ... FAILED
test legacy_pads_json_imported_only_when_empty ... ok
test second_open_does_not_convert_again ... ok
test theme_unknown_string_is_system ... ok
test v1_opens_and_migrates_to_user_version_2 ... ok
test result: FAILED. 9 passed; 4 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.13s
```
`second_open_does_not_convert_again` passed at RED: with no conversion at all it holds trivially; it is a regression guard that also asserts the backup keeps the original 0.125.

GREEN (`cargo test --test storage_migrate`): 13 passed, 0 failed. Full `cargo test`: all suites pass, no warnings.

## Files changed
- padvibe-rs/src-tauri/Cargo.toml (rusqlite features += "functions"; Cargo.lock unchanged)
- padvibe-rs/src-tauri/src/storage/migrate.rs
- padvibe-rs/src-tauri/tests/storage_migrate.rs (fixture file untouched; new tests adjust volumes via SQL before open)

## Existing tests updated (fixture meaning changed only)
Fixture kick pad volume and fader f1 volume are 0.5 linear; they now load as cbrt(0.5): updated in `pad_devices_reset_on_upgrade` and `null_and_invalid_columns_use_defaults` (tolerance 1e-9). The `pads.json` import test (0.25) is unchanged. Null Pad default 1.0 unchanged.

## Self-review
- Single transaction preserved; the function is registered before it starts.
- Backup is written before migration (existing); test asserts bytes equal the original.
- Non-numeric (TEXT/BLOB) volume becomes NULL rather than failing the migration.

## Concerns
- The 1.x `pads.json` import (`import_legacy_json`) still writes volumes as-is; those were linear gains too, so they are now treated as positions (louder/quieter mismatch). Spec only mentions the DB migration, so left untouched; one-line `cbrt` in `insert_pad` would fix it if wanted (and the 0.25 import test would change).

## Fix round 1: legacy pads.json volumes
`insert_pad` is only called by the legacy import (`insert_group`), so it converts there: `cbrt(volume).clamp(0,1)`, non-finite -> 0.0, missing -> model default 1.0 -> 1.0. Regular saves (Task 4) are not touched. The import reads no faders, so nothing to convert there.

Tests: `legacy_pads_json_imported_only_when_empty` now expects 0.25 -> 0.6299605249474366 (1e-9); new `legacy_pads_json_unity_and_silence_keep_their_positions` (1.0 -> 1.0, 0.0 -> 0.0, 3.0 -> 1.0, -1.0 -> 0.0, missing -> 1.0). `second_open_does_not_convert_again` also asserts the Rain pad is 0.5 after the first open.

RED (`cargo test --test storage_migrate` from padvibe-rs/src-tauri, before the change):
```
test legacy_pads_json_unity_and_silence_keep_their_positions ... FAILED
test legacy_pads_json_imported_only_when_empty ... FAILED
thread 'legacy_pads_json_unity_and_silence_keep_their_positions' (686249) panicked at tests/storage_migrate.rs:213:5:
thread 'legacy_pads_json_imported_only_when_empty' (686248) panicked at tests/storage_migrate.rs:172:5:
test result: FAILED. 12 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
```
GREEN (same command): 14 passed, 0 failed. Full `cargo test`: all suites pass, no warnings.
