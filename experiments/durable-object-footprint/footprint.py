#!/usr/bin/env python3
"""What one event costs on disk in the Durable Object store's schema (#564).

Fills SQLite files with synthetic events in the shipped schema and in each
candidate that would shrink it, and asks `dbstat` where the pages went.
The last table repeats `harness/workerd/test/footprint.test.ts`, which writes
through the adapter itself, so the two can be compared.
Standard library only. Usage: python3 footprint.py [events]
"""

import os
import random
import sqlite3
import sys
import tempfile

EVENTS = int(sys.argv[1]) if len(sys.argv) > 1 else 100_000
PAGE = 4096
TYPES = [
    "OrderPlaced", "OrderPaid", "OrderShipped", "OrderCancelled",
    "StockReserved", "StockReleased", "CustomerRegistered", "AddressChanged",
]

EVENT = """CREATE TABLE event (
    position INTEGER PRIMARY KEY AUTOINCREMENT,
    event_type TEXT NOT NULL, data BLOB NOT NULL, metadata BLOB,
    tags BLOB{tags_null}, origin_store {origin_type}, origin_position INTEGER,
    recorded_at INTEGER NOT NULL{unique})"""
TAG = """CREATE TABLE event_tag (
    tag TEXT NOT NULL, position INTEGER NOT NULL REFERENCES event(position){type},
    PRIMARY KEY (tag, position)) WITHOUT ROWID"""
UNIQUE = ", UNIQUE (origin_store, origin_position)"

# name: (tags column kept, type on event_tag, origin, extra index)
VARIANTS = {
    "as shipped": (True, True, "blob", None),
    "no tags on event": (False, True, "blob", None),
    "no tags on event, index to rebuild them": (
        False, True, "blob", "CREATE INDEX by_position ON event_tag(position, tag)"),
    "no type on event_tag": (True, False, "blob", None),
    "origin store as a small integer": (True, True, "integer", None),
    "local events carry no origin": (True, True, "none", None),
}


# 25 appends of 1,024 events, as the workerd test sends them.
HARNESS = (100, "harness")


def events(shape):
    """The same events for every variant: seeded, so a run is repeatable."""
    if shape == HARNESS:
        for position in range(1, 25 * 1024 + 1):
            number = (position - 1) % 1024
            yield position, "Written", b"x" * 100, [f"t0:{number}", f"t1:{number}"]
        return
    rng = random.Random(564)
    data_len, tag_style = shape
    for position in range(1, EVENTS + 1):
        order, customer = rng.randrange(EVENTS // 5), rng.randrange(EVENTS // 20)
        if tag_style == "short":
            tags = [f"customer:{customer:06}", f"order:{order:06}"]
        else:
            ids = random.Random(order), random.Random(-1 - customer)
            tags = [f"customer:{ids[1].getrandbits(128):032x}",
                    f"order:{ids[0].getrandbits(128):032x}"]
        yield position, rng.choice(TYPES), rng.randbytes(data_len), sorted(tags)


def build(path, variant, shape):
    keep_tags, keep_type, origin, extra = VARIANTS[variant]
    db = sqlite3.connect(path)
    db.execute(f"PRAGMA page_size = {PAGE}")
    db.execute(EVENT.format(
        tags_null=" NOT NULL" if keep_tags else "",
        origin_type="INTEGER" if origin == "integer" else "BLOB",
        unique=UNIQUE if origin != "none" else ""))
    if origin == "none":
        db.execute("CREATE UNIQUE INDEX origin ON event(origin_store, origin_position) "
                   "WHERE origin_store IS NOT NULL")
    db.execute("CREATE INDEX event_type_idx ON event(event_type, position)")
    db.execute(TAG.format(type=", event_type TEXT NOT NULL" if keep_type else ""))
    db.execute("ALTER TABLE event ADD COLUMN write_group INTEGER")
    db.execute("ALTER TABLE event ADD COLUMN group_guard BLOB")
    if extra:
        db.execute(extra)
    batch = 1024 if shape == HARNESS else 1
    store = {"blob": bytes(range(16)), "integer": 1, "none": None}[origin]
    # One event an append, which is how an application writes, but for the log
    # the workerd test sends in batches.
    for position, kind, data, tags in events(shape):
        encoded = "\x1f" + "".join(tag + "\x1f" for tag in tags)
        db.execute(
            "INSERT INTO event (position, event_type, data, tags, recorded_at) VALUES (?,?,?,?,?)",
            (position, kind, data, encoded.encode() if keep_tags else None,
             1_767_000_000_000 + position))
        row = (kind,) if keep_type else ()
        db.executemany(f"INSERT INTO event_tag VALUES (?,?{',?' * len(row)})",
                       [(tag, position, *row) for tag in tags])
        # The adapter stamps the origin and the write group last, on rows
        # already written, so they grow in place.
        if position % batch == 0:
            db.execute(
                "UPDATE event SET origin_store = ?, write_group = ?, "
                "origin_position = CASE WHEN ? THEN position END WHERE position > ?",
                (store, position - batch + 1, origin != "none", position - batch))
    db.commit()
    sizes = dict(db.execute("SELECT name, sum(pgsize) FROM dbstat GROUP BY name"))
    db.close()
    return sizes


def table(label, shape, variants, count):
    print(f"### {label}\n")
    print("| Variant | event | event_tag | origin index | type index | other | total | change |")
    print("|---|---|---|---|---|---|---|---|")
    base = None
    for variant in variants:
        with tempfile.TemporaryDirectory() as scratch:
            sizes = build(os.path.join(scratch, "log.db"), variant, shape)
        total = sum(sizes.values())
        base = base or total
        named = [sizes.pop(name, 0) for name in ("event", "event_tag")]
        named.append(sizes.pop("sqlite_autoindex_event_1", 0) + sizes.pop("origin", 0))
        named.append(sizes.pop("event_type_idx", 0))
        named += [sum(sizes.values()), total]
        cells = " | ".join(f"{size / count:.0f}" for size in named)
        print(f"| {variant} | {cells} | {(total - base) / base:+.0%} |")
    print()


def main():
    print(f"SQLite {sqlite3.sqlite_version}, {EVENTS:,} events of two tags, "
          f"{PAGE}-byte pages, bytes an event\n")
    for label, shape in {
        "113 bytes of data, 12 to 15-byte tags": (113, "short"),
        "113 bytes of data, 38 to 41-byte tags": (113, "uuid"),
        "500 bytes of data, 38 to 41-byte tags": (500, "uuid"),
    }.items():
        table(label, shape, VARIANTS, EVENTS)
    table("As the workerd test writes it", HARNESS, ["as shipped"], 25 * 1024)


if __name__ == "__main__":
    main()
