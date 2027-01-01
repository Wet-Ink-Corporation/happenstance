# Erase one person's data

> **Answers:** `how-to` — How do I erase one person's data from a log that can't be edited?

A customer asks to be forgotten. Their name is in an event, and
[an event can't be changed or deleted](what-is-left-out.md#erasing-personal-data).
You can still make their name unreadable everywhere the event went, while every
rule and every total that depends on the event keeps working.

The method is called **crypto-shredding**. You encrypt each person's details
with a key that belongs to them alone, and keep the key outside the log. To erase
the person, you destroy the key.

[The erasing example](../examples/erasing-a-customer/src/main.rs) runs every step
on this page against SQLite:

```console
cargo run -p erasing-a-customer
```

happenstance encrypts nothing itself, so the encryption crate is your choice. The
example uses `ring`. Whether this method is enough for the law you work under is a
question for your lawyer.

## Before you store the first event

Most of the work is deciding what goes where. It is hard to change later,
because an event that was written in the clear stays in the clear.

| What | Where it goes |
| --- | --- |
| A name, an email address, an address, free text about a person | In the payload, sealed under the person's key |
| What a rule or a total needs: amounts, dates, states | In the payload, in the clear |
| Who the event is about | In a [tag](carry-your-invariant.md#keep-personal-data-out-of-tags), as an opaque id such as `customer:7f3a` |
| Anything personal | Never in a tag, and not in metadata unless you seal it too |

An opaque id still points at a person for as long as something else says who it
is. Once their details are gone and no other system keeps the link, the id leads
nowhere.

The event holds the sealed value as plain bytes, so reading the event needs no
key:

```rust
use happenstance::{Codec, Json};
use serde::{Deserialize, Serialize};

/// A value only one customer's key can open.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Sealed {
    nonce: [u8; 12],
    bytes: Vec<u8>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Shop {
    CustomerRegistered { customer: String, contact: Sealed },
    OrderPlaced { customer: String, amount: u32 },
    CustomerErased { customer: String },
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // `contact` would come from your encryption crate.
    let registered = Shop::CustomerRegistered {
        customer: "7f3a".to_owned(),
        contact: Sealed { nonce: [0; 12], bytes: vec![0x9c, 0x41, 0xe0] },
    };

    // No key is involved in storing the event or in reading it back.
    let stored = Json.encode(&registered)?;
    assert_eq!(Json.decode::<Shop>(&stored)?, registered);
    Ok(())
}
```

This matters most for decisions. A
[decision model](carry-your-invariant.md) folds these events without opening
`contact`, so it gives the same answer before and after an erasure. If you opened
the details inside `decode` instead, one destroyed key would stop every decision
and every view that reads the event.

When you seal a value, give the encryption the person's id as *associated data*.
It is a second check: if a key is ever filed under the wrong person, their details
still don't open as someone else's.
[`keys.rs`](../examples/erasing-a-customer/src/keys.rs) does this.

## Keep the keys

Keep keys in a key management service if you have one. Otherwise use a database
of its own, with backups of its own. Don't put the keys in the database that holds
the log: a backup would then carry the lock and the key together, and restoring
it would undo every erasure since.

Make a person's key only once the log says they are new, and save it before you
append the event that needs it. If the program stops in between, you have a key
nothing uses. The other way round, you have details nobody can ever open. Never
make a key because one is missing: that hides a lost key behind a new one.

Record a destroyed key as destroyed. Don't only delete it. There are two reasons a
key can be missing, and they need opposite answers:

- **It was destroyed.** The person was erased. The view shows them as erased and
  carries on.
- **It is lost.** The key store is damaged, or you are connected to the wrong one.
  The view should stop with an error. If it carried on, it would blank every
  customer it read.

A view that stops keeps its checkpoint, so once the key store is repaired it
continues from there. If a key is gone for good and you know why, record it as
destroyed. The person's details are lost either way, and the view can move on.

## Erase someone

1. **Append the request.** Write an ordinary event, such as `CustomerErased`, with
   the same guard as any other command. From here on, decisions can refuse new
   orders for that customer.
   Asking twice should succeed and record it once.
2. **Destroy the key.** Read the `CustomerErased` events back from the log and
   destroy the key each one names. Destroying a key twice should change nothing.
3. **Let the views catch up.** Each view handles `CustomerErased` by clearing the
   columns that came from sealed values.

Do them in this order. If the program stops between the first two steps, the
request is still in the log, and running the second step again finishes the job.
So run it when your program starts too. The other way round, a program that
stops leaves a destroyed key and no record of why.

The third step is needed because a view holds its own copy. Destroying a key does
nothing to a name that is already in a row. A view you
[rebuild](rebuild-a-read-model.md) from the first event needs no special
handling: the key is gone, so the name never gets in.

## Find every other copy

The event is unreadable wherever it went, including in backups of the log made
before the request. What is left to find is copies of the *key*, and copies of the
*name* outside the log:

- **Backups of the key store.** Until the last one that holds the key expires,
  the person can be brought back. Keep these backups for as short a time as you
  can, and after restoring one, run the second step again before anything reads
  the keys.
- **Both backups together.** If you restore the log and the keys to a time before
  the request, the request is gone too, and nothing tells you. Keep a list of
  erased ids somewhere neither backup covers, and after any restore, erase
  everyone on it again.
- **Synced devices.** Sync copies events and never keys. If a device keeps keys of
  its own, it has to run the second step after it syncs. A device that never
  comes back online keeps what it had.
- **Deleted rows in a view's file.** A database can leave the old bytes in its file
  after a row changes. Keep a view that holds personal details in a file of its
  own, apart from the log. In SQLite the surest way to clear it is then to close
  the view, delete its file together with the `-wal` and `-shm` files beside it,
  and rebuild it. **Never delete a file that also holds the log.** To keep the
  file, run `VACUUM` and then `PRAGMA wal_checkpoint(TRUNCATE)`, and check that
  the pragma's first column is 0. A 1 means another connection was in the way and
  the old bytes may still be there.
- **Backups of a view.** They hold the name in the clear, and destroying the key
  does nothing to them. A view can be rebuilt, so the simplest answer is not to
  back it up. If it shares a file with the log, every backup of the log has the
  name in it too.
- **Programs that are still running.** A program that read the key before the
  erasure may still hold it in memory. Have it read the keys again, or restart it.
- **Everything that isn't the log.** Search indexes, logs, exports, analytics and
  emails you have sent are outside what a key can reach.

## Check that it worked

- Rebuild a view from the first event. The person is shown as erased, and their
  orders are still counted.
- Restore an old backup of the log and build a view from it, with the current key
  store. You should get the same answer.
- Search the log's file for a name you know is in it. You should find nothing,
  even before anyone asks to be erased. Search for an event type as well, so you
  know the search works, and for the name as your codec would write its bytes:
  JSON turns a list of bytes into numbers, so `Ada` becomes `65,100,97`.
- Build a view with an empty key store. It should stop with an error.

The example does all four, and
[its tests](../examples/erasing-a-customer/tests/runs.rs) check what it printed.
