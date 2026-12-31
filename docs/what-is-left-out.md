# What happenstance leaves to you

> **Answers:** `explanation` — What does happenstance not do, and what do people do instead?

happenstance stores events, checks a rule while it stores them, builds views from
them, and copies them between stores. Several things that other event sourcing
tools include are missing on purpose, and a few are only missing so far. This
page says which is which, so that you can plan for them now.

| You may be looking for | In happenstance | What to do |
| --- | --- | --- |
| [Snapshots](#snapshots) | Not yet | Narrow the rule |
| [Erasing personal data](#erasing-personal-data) | A guide is planned | Encrypt per person, and destroy the key |
| [Encryption](#encryption) | Left to you | Encrypt the disk, or the payload |
| [Sending messages](#sending-messages-to-other-systems) | Left to you | Use the log as the outbox |
| [Tenants](#tenants) | Left to you | One store for each, or a tag |
| [Being told about new events](#being-told-about-new-events) | Left to you | Ask again, or send your own signal |

## Snapshots

A **snapshot** is a saved copy of a decision's state, so that the next decision
does not start from the first event. happenstance has none. Every decision reads
the events its query names and folds them.

In most systems snapshots exist because a stream holds everything that ever
happened to one thing. Here a decision names only the events it needs, so the
first answer is to name fewer: a rule about seats does not need the events about
the course's title. Closing a period also works. An event that says "the balance
on 1 January was 400" lets a decision about this year ask only for this year's
events.

Do not fold from a read model instead. A view can be a moment behind, and a
decision made on it is not protected by the append's condition.

A saved starting point that keeps that protection is being considered in
[#569](https://github.com/Wet-Ink-Corporation/happenstance/issues/569), which has
the timings that would justify it.

## Erasing personal data

You cannot change or delete an event through happenstance. The specification
keeps it that way for all of 1.x
([ES-37](../spec/SPECIFICATION.md#es-37--eventstore-is-closed-over-insertion)).

The usual answer is **crypto-shredding**: encrypt each person's data with a key
of their own, and destroy the key when they ask to be forgotten. The events stay
and still count, but nobody can read that part of them again.

Three things decide whether it works, and all three are easier to get right
before the first event than after:

- **Keep personal data out of tags.** Tags are how events are found, so they are
  stored as they are and cannot be encrypted afterwards. Use an opaque id such as
  `student:7f3a`, never an email address or a name.
- **Views hold copies.** Destroying a key does nothing to a row you already
  wrote. Rebuild the view, or delete the row.
- **Copies need the key destroyed too.** That includes backups of the key store,
  and every device that synced the events and cached a key.

A worked example is planned in
[#562](https://github.com/Wet-Ink-Corporation/happenstance/issues/562).

You can delete rows from the log with SQL. The store copes, and a store that
syncs remembers what was removed. But a rule that depended on those events no
longer sees them, so it is for retention, where the rule no longer needs them, and
not a way to erase one person from a rule that is still in use.

## Encryption

happenstance encrypts nothing. Event payloads are bytes it never looks at, so
where the encryption goes is your choice:

- **On the disk or in the database**, with what your platform provides. That
  covers a stolen disk and changes nothing in your code.
- **Inside the payload**, in your `DomainEvent`'s `encode` and `decode`. That
  covers anyone who can query the database. A decision or a view then needs the
  key, and a payload that can no longer be decrypted needs a value of its own in
  your event type. If it is an error, the view stops there.

The event's type and its tags are readable in both cases, because the store
searches by them.

## Sending messages to other systems

An **outbox** is a table of messages written in the same transaction as the
change they announce, so that neither can happen without the other. Here the log
does that job already: the event is both the change and the announcement. No
second table has to agree with it.

So send messages from a reader of the log, never from inside a decision. A
decision may run several times before it succeeds, and may still be refused
after it ran. The shape is a projection:

1. Its `apply` writes one row per message to send, keyed by `Delivered::id`.
   Those rows commit together with the checkpoint, so each event gives one row.
2. A separate worker sends each row and then marks it sent.

A worker that stops between sending and marking sends that message again. No
design removes that gap, so put the event's id in the message and let the
receiver ignore one it has seen.

**Rebuilding such a view sends everything again.** Give it a name of its own,
keep it apart from the views you rebuild, and protect it from a reset where your
store can: `SqliteProjectionStore::protect_from_reset` is one.

## Tenants

There is no tenant anywhere in the API. Two arrangements work:

- **One store for each tenant.** A SQLite file, a Postgres schema or a Durable
  Object each. A mistake in a query cannot cross over, and one tenant can be
  backed up, moved or deleted alone. Sync copies a whole store, so this is the one
  to choose if a device may hold only its own tenant's events. Every migration
  runs once for each.
- **One store, and a tag such as `tenant:acme` on every event.** There is one
  thing to run, and rules can span tenants. Every query has to name the tag, and
  one that forgets it reads everybody's events. Build the tag into the type you
  make every query from, so that forgetting it does not compile.

[Choose a topology](choose-a-topology.md) goes further into the first.

## Being told about new events

A store does not announce new events
([ES-32](../spec/SPECIFICATION.md#es-32--no-tail-or-subscription-seam-at-01)). A reader finds out by asking again, and
[run happenstance in production](run-in-production.md#keep-the-read-models-current)
has the loop.

If a second is too long to wait, have the code that wrote the event send a signal
of its own: a channel in the same process, `NOTIFY` in Postgres, or an alarm in a
Durable Object. Treat it as a hint to look sooner. A signal can be lost, so keep
the loop.
