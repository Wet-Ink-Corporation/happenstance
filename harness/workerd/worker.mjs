// The Worker's entry point: `worker-build`'s Rust Durable Object, with each
// request raced against a Rust panic, behind a token-guarded router.
//
// Both halves are JavaScript on purpose. A failing conformance rule panics, and
// under `panic = "abort"` that traps the wasm instance inside a microtask: the
// promise the request awaits never settles, and anything else awaiting the same
// instance — an entry point written in Rust, for one — dies with it.
// `relay_panics` (src/object.rs) calls `globalThis.__harnessPanic` with the
// panic's message before the trap, so the object's request rejects at once with
// the assertion's own text, and this router, which owns no wasm, reports it.
// `relay_panics` also has the next new object run on a fresh instance; one built
// before the panic is dead. Left to `worker` 0.10, a panic ends the whole isolate.
import { ConformanceObject as RustObject } from "./build/index.js";

// The idle measurement's positive control: `/idle-control/<route>` is
// `/idle/<route>` with a timer pending in between.
const CONTROL = "/idle-control/";

// The bookmark calls of the re-mint leg (#298, src/remint.rs), which the
// `worker` crate does not bind: `/bookmark/current` and
// `/bookmark/restore?bookmark=<b>`.
const BOOKMARK = "/bookmark/";

// The reason `ctx.abort` is given, and so the text a restore's request fails
// with: the runner tells this expected failure from any other by it.
const RESTORING = "restoring a bookmark";

// How a runtime with no point-in-time recovery refuses a restore (local
// `workerd` 1.20260815.1), and the fixed text the object answers in its place.
const NO_PITR = "does not implement point-in-time recovery";
const NO_PITR_ANSWER = "this runtime does not implement point-in-time recovery";

// The `transactionSync` probe (#108, part F): `/transaction-probe/<case>`. The
// ingest store behind `cfg(test)` in
// `crates/happenstance-cloudflare/src/event_store/ingest.rs` runs each call in
// one `ctx.storage.transactionSync`, and the gate checks it against a
// `node:sqlite` model of that primitive (`transaction/model.rs`). These cases measure
// the properties the model assumes on the real runtime. JavaScript, so that what
// is measured is the primitive itself and not the crate's binding of it.
const TRANSACTION_PROBE = "/transaction-probe/";

// The failure path's own check: `/failing-rule/<name>` runs the named rule on a
// Rust object whose `sql.exec` always throws, so the rule fails by its own
// assertion. test/failing-rule.test.ts asserts that the assertion's text comes
// back and that the next object still answers. A green suite never takes this
// path.
const FAILING_RULE = "/failing-rule/";

// The probe's tables. Neither collides with the adapter's: its tables are
// `event`, `event_tag`, `store_meta` and their namespaced twins.
const PROBE_COUNTED = "transaction_probe_counted";
const PROBE_UNIQUE = "transaction_probe_unique";

// Each case, by name, over one object's storage. Each answers a plain object
// the runner asserts on; none asserts here.
const TRANSACTION_CASES = {
  // 1. The primitive is there to call.
  "is-a-function": (storage) => ({ type: typeof storage.transactionSync }),

  // 2. A throwing callback takes its rows and the AUTOINCREMENT counter with
  // it, and the caller receives the very value thrown. The row written before
  // the call puts a `sqlite_sequence` row in place to compare.
  "throw-rolls-back": (storage) => {
    const sql = storage.sql;
    sql.exec(`CREATE TABLE IF NOT EXISTS ${PROBE_COUNTED} (id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT)`);
    sql.exec(`INSERT INTO ${PROBE_COUNTED} (v) VALUES ('before')`);
    const before = counted(sql);
    const thrown = new Error("the probe's own throw");
    let caught;
    try {
      storage.transactionSync(() => {
        sql.exec(`INSERT INTO ${PROBE_COUNTED} (v) VALUES ('one')`);
        sql.exec(`INSERT INTO ${PROBE_COUNTED} (v) VALUES ('two')`);
        throw thrown;
      });
    } catch (error) {
      caught = error;
    }
    return { before, after: counted(sql), rethrownSame: caught === thrown };
  },

  // 3. A returning callback commits, and its value is the call's.
  "return-commits": (storage) => {
    const sql = storage.sql;
    sql.exec(`CREATE TABLE IF NOT EXISTS ${PROBE_COUNTED} (id INTEGER PRIMARY KEY AUTOINCREMENT, v TEXT)`);
    const before = counted(sql);
    const returned = storage.transactionSync(() => {
      sql.exec(`INSERT INTO ${PROBE_COUNTED} (v) VALUES ('kept')`);
      return 7;
    });
    return { before, after: counted(sql), returned };
  },

  // 4. `UPDATE OR IGNORE … RETURNING` yields no row when the update meets a
  // UNIQUE conflict, and leaves the row alone; the control, with no conflict,
  // yields one. This is how the ingest stamp tells a redelivery from a landing.
  "update-or-ignore-returning": (storage) => {
    const sql = storage.sql;
    sql.exec(`CREATE TABLE IF NOT EXISTS ${PROBE_UNIQUE} (id INTEGER PRIMARY KEY, v TEXT UNIQUE)`);
    sql.exec(`INSERT INTO ${PROBE_UNIQUE} (id, v) VALUES (1, 'a'), (2, 'b')`);
    const conflicting = sql
      .exec(`UPDATE OR IGNORE ${PROBE_UNIQUE} SET v = 'a' WHERE id = 2 RETURNING id`)
      .toArray().length;
    const untouched = sql.exec(`SELECT v FROM ${PROBE_UNIQUE} WHERE id = 2`).toArray()[0]?.v;
    const control = sql
      .exec(`UPDATE OR IGNORE ${PROBE_UNIQUE} SET v = 'c' WHERE id = 2 RETURNING id`)
      .toArray().length;
    return { conflicting, untouched, control };
  },

  // 5. Transaction control through `exec` is refused, which is the crate's
  // own claim (`event_store.rs`'s module docs) and why the primitive is used.
  "savepoint-through-exec": (storage) => ({
    savepoint: refusal(() => storage.sql.exec("SAVEPOINT transaction_probe")),
    begin: refusal(() => storage.sql.exec("BEGIN")),
  }),
};

// The rows one request read (#553, #554): `/read-cost/<route>`. A Durable
// Object bills by rows read and every cursor counts them, but the adapter's
// surface has no way to ask, so the count is taken here, around `sql.exec`, on
// the adapter's own unmodified statements. `/read-cost/seed?events=<n>` fills
// the log; src/read_cost.rs says what the other routes run.
const READ_COST = "/read-cost/";

// The week-long run on one deployed object (#559, src/soak.rs), metered the
// same way, because the run stops on the rows it has written.
const SOAK = "/soak/";

// Seeds positions 1 to `events` in SQL: a log long enough to tell a linear cost
// from a quadratic one takes far longer to append than to read. The log is the
// one `Shape`'s documentation in src/read_cost.rs describes.
function seedLog(sql, events) {
  sql.exec(
    `WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?)
     INSERT INTO event (position, event_type, data, metadata, tags, origin_store, origin_position, recorded_at)
     SELECT i, CASE WHEN i % 1000 = 0 THEN 'Rare' WHEN i % 2 = 0 THEN 'Even' ELSE 'Odd' END,
            x'00', NULL, x'1f', zeroblob(16), i, 0 FROM n`,
    events,
  );
  for (const [tag, every] of [["a:all", 1], ["b:half", 2], ["z:rare", 1000]]) {
    sql.exec(
      "INSERT INTO event_tag (tag, position, event_type) SELECT ?, position, event_type FROM event WHERE position % ? = 0",
      tag,
      every,
    );
  }
}

// `ctx`, with every cursor its `sql.exec` opens kept in `cursors`. A plain
// object rather than a patched runtime one: the adapter reaches the storage
// through `ctx.storage.sql`, and the ingest store asks for `transactionSync`.
function metered(ctx, cursors) {
  const sql = {
    exec(...args) {
      const cursor = ctx.storage.sql.exec(...args);
      cursors.push(cursor);
      return cursor;
    },
  };
  const transactionSync = (work) => ctx.storage.transactionSync(work);
  return { id: ctx.id, storage: { sql, transactionSync } };
}

// The counted table's rows and its `sqlite_sequence` value.
function counted(sql) {
  const rows = sql.exec(`SELECT count(*) AS n FROM ${PROBE_COUNTED}`).toArray()[0].n;
  const sequence = sql
    .exec("SELECT seq FROM sqlite_sequence WHERE name = ?", PROBE_COUNTED)
    .toArray()[0]?.seq ?? null;
  return { rows, sequence };
}

// Whether `statement` threw, and with what message.
function refusal(statement) {
  try {
    statement();
    return { refused: false };
  } catch (error) {
    return { refused: true, message: error instanceof Error ? error.message : String(error) };
  }
}

export class ConformanceObject {
  constructor(ctx, env) {
    this.ctx = ctx;
    this.env = env;
    this.inner = new RustObject(ctx, env);
    // Which construction of the object answered: the week-long run counts them.
    this.instance = crypto.randomUUID();
  }

  fetch(request) {
    const url = new URL(request.url);
    if (url.pathname.startsWith(CONTROL)) {
      return this.control(url, request);
    }
    if (url.pathname.startsWith(BOOKMARK)) {
      return this.bookmark(url);
    }
    if (url.pathname.startsWith(TRANSACTION_PROBE)) {
      return this.transactionProbe(url);
    }
    if (url.pathname.startsWith(FAILING_RULE)) {
      return this.failingRule(url);
    }
    if (url.pathname.startsWith(READ_COST) || url.pathname.startsWith(SOAK)) {
      return this.readCost(url, request);
    }
    return relayed(() => this.inner.fetch(request));
  }

  failingRule(url) {
    const exec = () => {
      throw new Error("the failing rule's storage refuses every statement");
    };
    const broken = new RustObject({ id: this.ctx.id, storage: { sql: { exec } } }, {});
    url.pathname = `/rule/${url.pathname.slice(FAILING_RULE.length)}`;
    return relayed(() => broken.fetch(new Request(url)));
  }

  // One metered request, answered as JSON: the adapter's own answer, the
  // statements it issued and the rows they read and wrote;
  // test/read-cost.test.ts, test/write-cost.test.ts, test/footprint.test.ts and
  // soak/ assert. A failure answers as the adapter's request did.
  async readCost(url, request) {
    if (url.pathname === `${READ_COST}seed`) {
      seedLog(this.ctx.storage.sql, Number(url.searchParams.get("events")));
      return new Response("seeded");
    }
    const cursors = [];
    const object = new RustObject(metered(this.ctx, cursors), this.env);
    const response = await relayed(() => object.fetch(request));
    if (response.status !== 200) {
      return response;
    }
    // Read after the request: a cursor counts as it is drained.
    const rowsRead = cursors.reduce((sum, cursor) => sum + cursor.rowsRead, 0);
    const rowsWritten = cursors.reduce((sum, cursor) => sum + cursor.rowsWritten, 0);
    return Response.json({
      answer: await response.text(),
      statements: cursors.length,
      rowsRead,
      rowsWritten,
      databaseSize: this.ctx.storage.sql.databaseSize,
      instance: this.instance,
    });
  }

  // One `transactionSync` case, answered as JSON; test/transaction.test.ts
  // asserts. A case that throws where it should not is a 500 carrying the
  // message, so the runner reports what the runtime said.
  transactionProbe(url) {
    const name = url.pathname.slice(TRANSACTION_PROBE.length);
    if (!Object.hasOwn(TRANSACTION_CASES, name)) {
      return new Response(`no transaction probe ${name}`, { status: 404 });
    }
    try {
      return Response.json(TRANSACTION_CASES[name](this.ctx.storage));
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      return new Response(`the probe threw: ${message}`, { status: 500 });
    }
  }

  // The positive control for the idle measurement (#262 item 2,
  // test/idle.test.ts): the same hold as `/idle/...`, plus a pending timer of
  // the kind a write-behind store would keep for its flush. An object with a
  // timer pending is not idle, so the platform must NOT evict it, which is
  // what shows that the measurement can tell a busy object from an idle one.
  // The interval is owned: set only once Rust has armed, cleared on release.
  async control(url, request) {
    const route = url.pathname.slice(CONTROL.length);
    if (route === "release") {
      clearInterval(this.flush);
      this.flush = undefined;
    }
    url.pathname = `/idle/${route}`;
    const response = await relayed(() => this.inner.fetch(new Request(url, request)));
    if (route === "arm" && response.status === 200 && this.flush === undefined) {
      this.flush = setInterval(() => {}, 1_000);
    }
    return response;
  }

  // The re-mint leg's bookmark calls. `current` answers the bookmark as text.
  // `restore` arranges for the next session to start from the bookmark and
  // then ends this one, because a restore applies only when the object
  // restarts: its request therefore fails, with RESTORING as the message.
  // A runtime that does not implement a restore throws instead, and that
  // throw is answered as a 501 with NO_PITR_ANSWER, which is what local
  // `workerd` does (test/remint.test.ts pins it). Any other throw is a 500.
  async bookmark(url) {
    const route = url.pathname.slice(BOOKMARK.length);
    try {
      if (route === "current") {
        return new Response(await this.ctx.storage.getCurrentBookmark());
      }
      if (route !== "restore") {
        return new Response(`no bookmark route ${route}`, { status: 404 });
      }
      const bookmark = url.searchParams.get("bookmark");
      if (!bookmark) {
        return new Response("bookmark= is required", { status: 400 });
      }
      await this.ctx.storage.onNextSessionRestoreBookmark(bookmark);
    } catch (error) {
      // The caller gets a fixed text, never the error itself: the detail goes
      // to the Worker's log. The one refusal the runners act on, a runtime
      // that implements no restore, is recognised here and named.
      console.error("a bookmark call threw", error);
      const message = error instanceof Error ? error.message : "";
      return message.includes(NO_PITR)
        ? new Response(NO_PITR_ANSWER, { status: 501 })
        : new Response("the bookmark call failed; the Worker's log has the error", { status: 500 });
    }
    this.ctx.abort(RESTORING);
    // Not reached: `abort` throws into this request.
    return new Response("the object did not restart", { status: 500 });
  }

  // A hibernatable WebSocket's events arrive here, on whichever construction of
  // the object is current, including one built to receive this very message
  // after a hibernation.
  webSocketMessage(ws, message) {
    return relayed(() => this.inner.webSocketMessage(ws, message));
  }

  webSocketClose(ws, code, reason, wasClean) {
    return relayed(() => this.inner.webSocketClose(ws, code, reason, wasClean));
  }

  webSocketError(ws, error) {
    return relayed(() => this.inner.webSocketError(ws, error));
  }
}

// Every call into the Rust object that is still in flight. A panic traps the
// one wasm instance they all share, so the relay rejects every one of them.
// A set rather than one slot: calls overlap (the hibernation cells run
// concurrently), and each call removes only its own entry when it settles, so
// one call finishing never disarms another's relay.
const inFlight = new Set();
globalThis.__harnessPanic = (message) => {
  for (const reject of inFlight) {
    reject(new Error(`Rust panic: ${message}`));
  }
};

// Races one call into the Rust object against the panic relay.
async function relayed(call) {
  let entry;
  const panicked = new Promise((_, reject) => {
    entry = reject;
  });
  inFlight.add(entry);
  try {
    return await Promise.race([call(), panicked]);
  } finally {
    inFlight.delete(entry);
  }
}

// `/do/<object>/<route>`, forwarded to the object named `<object>`.
//
// Only the deployed leg comes through here; the local runner reaches the
// binding directly. It refuses everything unless `HARNESS_TOKEN` (a var or a secret) is
// set and the request carries it as a bearer token: an open harness would be a
// public endpoint for running arbitrary-width SQL against a billed account.
export default {
  async fetch(request, env) {
    if (!env.HARNESS_TOKEN) {
      return new Response("the harness token is not configured", { status: 403 });
    }
    if (request.headers.get("authorization") !== `Bearer ${env.HARNESS_TOKEN}`) {
      return new Response("forbidden", { status: 403 });
    }
    const match = /^\/do\/([^/]+)\/(.+)$/.exec(new URL(request.url).pathname);
    if (!match) {
      return new Response("expected /do/<object>/<route>", { status: 404 });
    }
    const [, object, route] = match;
    const stub = env.CONFORMANCE.get(env.CONFORMANCE.idFromName(object));
    // The original request, re-addressed: its method, body and `Upgrade`
    // header go through, and the object's answer comes back unchanged, so a
    // `101` carries its WebSocket. Only a refusal gains a header: 500 is also
    // what the platform answers for an object that failed, and a runner that
    // tries those again must not try the object's own again. The query string
    // goes with the route.
    const target = `https://harness/${route}${new URL(request.url).search}`;
    try {
      const response = await stub.fetch(new Request(target, request));
      if (response.status < 400) {
        return response;
      }
      const refusal = new Response(response.body, response);
      refusal.headers.set("x-object-answered", "1");
      return refusal;
    } catch (error) {
      // The message only — it carries the panic's assertion text, which the
      // runner reports; the error itself would also carry its stack.
      const message = error instanceof Error ? error.message : "the object failed without an Error";
      return new Response(message, { status: 500 });
    }
  },
};
