# course-subscriptions

**Start here.** Students subscribe to courses. A course must exist and have a
seat left, and a student can't take the same course twice. Each subscription
checks all of that at once, across the course's events and the student's.

It shows a decision model over two things, one conditional append that guards
both, and what a refusal looks like. The log is in memory, so there is nothing
to set up.

```console
cargo run -p course-subscriptions
```

Next: [`transfers-on-sqlite`](../transfers-on-sqlite) does this on a real
database, and [`handles-and-quotas`](../handles-and-quotas) has harder rules.
