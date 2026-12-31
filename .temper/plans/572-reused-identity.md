# 572, second half: report a reused identity

Design: `.kb/decisions/0124-a-reused-identity-is-reported-not-refused.md`.

## Progress

- Red: `a_reused_identity_is_skipped_and_reported` on `MemoryIngestStore`, before `Ingested::diverged` was filled:
  "six reused identities ... was reported as []". Green once `memory_ingest.rs` compared.
- The adapters' own red runs were not recorded. `SkipsInSilence`, which is what each did before, fails the rule in
  `wrong_ingest_stores.rs`.
- Review 1 (F1): `ReportsARemovedIdentity` fails only `a_removed_event_is_not_readmitted`, by the check added for it.
- Live: Postgres 91 and Neon 107 ingest tests green on a local PostgreSQL 16 (Neon through a stand-in endpoint). With
  300,000 rows and no planner switches, both comparisons seek `event_origin_idx`.
