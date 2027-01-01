# Let a device hold only part of a log

> **Answers:** `how-to` — How do I sync a device that may not, or need not, hold the whole log?

[Sync a device to a central store](sync-a-device.md) gives every device the
whole log. This page is for when that is too much. One person may see the shop
and not the payroll, or a phone needs this year and not the last twenty. By the
end you will have a hub that keeps everything, and devices that each hold one
part.

The pieces are all in
[`part_of_a_log`](../examples/two-devices-one-seat/src/part_of_a_log.rs), a
program on SQLite files that the build tests. The code on this page is taken
from it and not compiled here. Run it with:

```text
cargo run -p two-devices-one-seat --example part-of-a-log
```

## The shape

Sync has no filter, and a store offers everything it holds. So give each part a
store of its own:

- **The hub** keeps the whole log, and every rule is judged there.
- **A slice store** holds one part. It is an ordinary event store beside the hub.
  People with the same access share one.
- **The hub's own edge** feeds it. The edge reads the hub through a view that
  shows only what belongs to the part, and brings back what devices pushed.
- **A device** syncs the slice store whole, exactly as on the page before this
  one. It does not know that there is more.

You write each event once, to the hub or to a device. The edges do the copying,
and every copy keeps the identity its first store gave it.

[ADR-0129](../.kb/decisions/0129-part-of-a-log-is-a-slice-store.md) has the
alternatives and why they lost. The shortest: serving the filtered view straight
to devices needs no copy, and then a device silently misses events when you
widen what it may see.

## Mark what belongs to a part

Use a tag. Every event of the shop carries `area:shop`, and the payroll's carry
`area:payroll`. Two things follow from how sync moves events:

- **A write crosses whole or not at all.** If one append holds an event for the
  shop and one for the payroll, neither reaches the shop's slice. Append them
  separately when each part should see its own half.
- **A tag cannot be added later.** Events are never changed, so decide what
  divides the log before you need the division.

## Feed the slice store

[`slice.rs`](../examples/two-devices-one-seat/src/part_of_a_log/slice.rs) is the
view, about 130 lines to copy into your server. happenstance does not ship it.
Give it the hub and the tag, and step an edge between it and the slice store:

```text
let view = Slice::new(hub.clone(), Tag::key_value("area", "shop")?);
let shop = SqliteEventStore::open("shop.db")?;
let peer = StoreSyncPeer::new(shop.clone(), shop.clone());

let mut feed = Edge::new().with_adjudicator(rule);
feed.step(&peer, &view).await?;
```

Run this edge on the server, after the hub is written to and after a device
pushes. Keep its watermark and its reading place as you would for
[any other edge](sync-a-device.md#keep-the-sync-position-across-a-restart).

`with_adjudicator` mounts the hub's rule, and the next section says why it has
to be there.

## Judge what comes back at the hub

A device decides against what it holds. The shop's till knows that 15 of a
budget of 100 is spent, so it spends 50. It cannot know that the payroll has
used 60 more, and it must not be told. The purchase lands on the till, and then
in the hub, which sees all of it and answers with a reversal.

Two things to get right:

- **The answer must carry the part's tag.** The reversal is an event like any
  other. Without `area:shop` on it, the view keeps it out of the shop's slice,
  and because the purchase and its answer are one write, the device hears
  nothing at all. Nothing reports this.
- **The rule must read the hub**, and never the slice store, or it is as blind as
  the device.
- **One writer at a time.** The edge asks the rule first and writes afterwards, so
  something the hub appends in between is not counted, and nothing judges it
  later. Run hub writes and feeds one after another, or check the total again
  after each feed.

The rule judges only what arrives from a slice store. A decision made at the hub
reads the whole account itself, as any other decision does.

An answer also tells the device something: that a purchase it thought was fine
was not. If that says too much, or if the decision cannot be undone, do not let
the device take it. Send the command to the hub and decide there.

## Check a push before it lands

Ingest never refuses an event for what it says
([SY-1](../spec/SPECIFICATION.md#51-the-bound-decision-ingest-never-rejects)).
So nothing in happenstance stops the shop's till from pushing a payroll event,
and the edge would carry it into the hub. Put a check in front of the slice
store.
[`push_check.rs`](../examples/two-devices-one-seat/src/part_of_a_log/push_check.rs)
wraps the store that the device's peer ingests into:

```text
let area = Tag::key_value("area", "shop")?;
let checked = Checked::new(shop.clone(), area, hub.store_id(), is_spending);
let far = StoreSyncPeer::new(shop.clone(), checked);

serve_sync(&far, route, &request).await?
```

It lets a device write only what passes all three of these:

- **The event is in this part and no other.** It carries `area:shop` and no second
  `area`. An event tagged for both would reach the payroll's devices from a shop's.
- **It does not claim to have been written by the hub.** A hub that meets such a
  claim
  [takes itself for a restored backup](../spec/SPECIFICATION.md#53-identity-and-idempotent-ingest)
  and stops its edge, for everyone on that part.
- **Your application says a device may write it.** That is the last argument, a
  function of your own. Here it accepts spending with a readable amount that is
  within the budget. So a till can't write a reversal, which would free budget it
  never had.

An event the slice store already holds passes, because ingest skips it. A device
whose sync position was lost sends back what it once pulled.

**The check doesn't ask which device wrote an event.** One till can push an event
under another till's identity, and the other till's own event with that number is
then skipped for good. If you don't trust the devices on one part that far, have
your server remember each device's store id when it signs in, and refuse a new
event that carries a different one.

**Never let a device write something that makes the hub's rule fail.** A rule that
returns an error stops the edge, and the same event stops it again after every
restart. Refuse what the rule can't read here, and have the rule pass over events
that are not its business.

A refusal has the class `Park`. The device pushes nothing more, goes on
receiving, and reports
[`EdgeState::PushParked`](sync-a-device.md#when-central-can-never-take-a-write).

Who may use which slice store is your server's to decide, before it calls
`serve_sync`. Take it from who is signed in, and never from something the device
says about itself.

## Hold only a recent window

The same view can start late: `Slice::new(hub, tag).since(position)` leaves out
every write at or below that position in the hub.

A total over a window is not the total. An order opened before the window has
only its later events on the device, so a decision about it is wrong. Choose the
window by what is still open and not by date alone, which needs that fact in a
tag. Or append an event that carries the old balance forward, and start the window
just before it: pass the position of the last write that precedes it, because the
write at the position you pass is left out.

The window does not move. To move it, make a new slice store.

## Change what a part holds

Never change which events a slice store may hold once a device has synced it.
Make a new store and point devices at that. A device that was linked to the old
one stops with `StopCause::Incarnation` and mixes nothing. Push what it still has
to the old store first, and then start it again from an empty file.

## When access ends

Stop serving the store to that person. Answer with an error of class `Stop`, and
the device's edge halts and says so.

**What the device already holds stays there.** So do events it had not pushed.
Your application can delete the file when it learns that access has ended, and a
device that never asks again never learns. If that is not enough, the events
should not have been on the device.
[Erase one person's data](erase-personal-data.md) has the one tool that reaches
copies: encrypt the payload, and destroy the key.

Access that ends for one person is not a new slice, as long as the others keep
theirs.

## What it costs

A slice store is a second copy of its events, for each slice and not for each
device. Measured on SQLite, with 200 bytes of payload and two tags on every
event:

| Store | Events | File |
| --- | --- | --- |
| The hub | 100,000 | 41.1 MB |
| A slice store with half of them | 50,000 | 19.6 MB |

That is about 400 bytes an event in both, so a slice costs its share of the hub.
Ten slices that divide the log between them cost one more hub. Ten that each hold
most of it cost nearly ten. When there are as many slices as people, think again
before you build this.

Each feed reads the hub from the last write that belonged to the part. A quiet
part beside a busy one reads the busy one's writes again every time, until it gets
a write of its own.

A device is also one step further from the hub. What the hub writes reaches it
after the feed has run and then the device's own sync.

And a device can tell that there is more. Each event keeps the position it had in
the hub, and the numbers have gaps.
