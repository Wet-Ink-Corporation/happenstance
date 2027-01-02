# A backup and restore run on a deployed object (#805)

**Goal.** Fill a real object with about 232,000 events, back it up while saves go on, restore into a second object,
and judge both. The owner approved it on 2027-01-02 as something `1.0.0` waits for, and starts it by hand.

**Shape.** The harness's existing routes stay as they are, with their tests. New ones move a file in pieces:
`FileStream` owns the store and the export that borrows it in one boxed `async` block, and hands chunks over through
an `Rc<Cell<Option<_>>>` that one `poll_next` fills and empties. Checked files are kept on the object, because a file
is sent once to be checked and once to be read.

**Alternatives.** A channel crate (a new dependency for one value at a time). One chain of small files with
`Export::stop` (answers a different question than the one asked). Each file sent twice in one body (near the 100 MB
request limit).

**Tests.** `test/backup-run.test.ts`: whole; an append's answer lost; a restore cut short and the object evicted; no
answer at all; a damaged file; a stray event; a changed event that only the second judge can see.

**Human decisions.** Starting it. No new dependency, lint or public API change.

**Progress.** Written test after code for the streaming half, whose first run was the local rehearsal. The review
found two faults in the driver and smaller ones. Red first for those: `a save given up in doubt` ("the restore
answered 2810 for a log of 2809"), `a file … that breaks off` (passed), `a failure of the library's own` (was tried
again), `an export that cannot begin` (the body broke off with no reason). The second pass found that a
refusal sent before the upload ended was lost: `a refused upload is read to its end` (2 of 40 pieces read). Rehearsed at full
size on `v1.0.0-rc.1` under local `workerd`: passed, 234,295 events.
