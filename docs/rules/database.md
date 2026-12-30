# Rules: database

`crates/server/src/persistence`. Design: PERSISTENCE-SPEC.md §1, §2.

- **Never edit a migration that has shipped.** An applied migration does not run again, so the change reaches new databases only. A repair is a migration of its own, and does nothing where it is already true. `MIGRATIONS`, `0010_repairs.sql`
- **All ten migrations stay.** A database of 1.5.2 (schema 8) must open. `MIGRATIONS`
- **A migration is one way.** An older server refuses the database; going back means restoring a backup. Say so in the CHANGELOG. `persistence/store.rs`
- **The tick never waits for the store.** One thread owns the connection. Reads are asked with `ask` and answered by `poll`. `Persist::ask`, `Persist::poll`
- **Nothing on a CLI read path commits or restarts the WAL.** The running server reads either as a change and reloads. Listings open the database read-only. `Sqlite::open_read_only`
- **A CLI change reaches a running server in about 3 s.** It polls `data_version` every 2 s. Only what changed is sent.
- **A command that writes a table `load_policy` reads says so.** Counting every write made snapshots stale for a read mark. `Command::changes_policy`
