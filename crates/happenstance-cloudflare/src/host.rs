//! The Durable Object host: one object's `state`, stood up so that a store can
//! be hung off it.
//!
//! # What this is, exactly
//!
//! A JavaScript object shaped like the Workers `DurableObjectState` the runtime
//! hands a `#[durable_object]` class, backed by **real SQLite** — Node's own
//! `node:sqlite`, which is the same engine a Durable Object runs. The adapter
//! reaches it through `worker::State::from(DurableObjectState)` →
//! `state.storage().sql()` → `worker::SqlStorage::exec`: the production path,
//! unmodified, with `worker`'s real `wasm-bindgen` externs in the middle.
//!
//! So what is doubled here is the *runtime*, never the adapter. Every statement
//! this crate's tests observe is rendered by the adapter, marshalled by
//! `worker`, and executed by SQLite; the types it produces are the ones
//! production uses.
//!
//! # A test-and-example surface, and not a second public API
//!
//! It is `pub`, and that is a visibility decision taken deliberately in the
//! crate root rather than an accident of refactoring. A conformance run needs
//! something to hang the store off, and the run lives in `tests/` — a **second
//! compilation unit**, from which a `#[cfg(test)]` module in `src/lib.rs`
//! cannot be named at all. That constraint is what moved this module out of
//! `#[cfg(test)]`. It is not a promise about the shape of a Durable Object
//! host, and the adapter itself stays a library type that any real
//! `#[durable_object]` class can hold — [`crate::CloudflareEventStore::new`] is
//! the one construction seam, and this module reaches it by exactly the call a
//! production class would make.
//!
//! It is *unconditional* rather than `#[cfg(target_arch = "wasm32")]` for the
//! reason the crate documentation gives about the host build generally: every
//! `worker` binding links off-target and resolves to a `wasm-bindgen` stub that
//! panics when called. So this module compiles everywhere and
//! [`DurableObjectHost::new`] can only *run* where a JavaScript heap exists,
//! which is the honest shape — a fixture that cannot connect is a broken test
//! environment, and it says so by panicking rather than by not existing.
//!
//! # What it is *not*, what is still owed, and who owns the difference
//!
//! **It is not a Durable Object runtime, and nothing in this crate may be read
//! as saying it is.** It is a Node process holding real SQLite behind the
//! `DurableObjectState` shape. `workerd` is nowhere in it: no isolate, no
//! eviction, no hibernation, no I/O gate, no event loop re-entering the object
//! mid-`await`, and none of the platform's storage ceilings on a row or a
//! database. What it **does** model, because the conformance suite needs them
//! and they are properties of the *object* rather than of the isolate, is a
//! **reopen** — see [`DurableObjectHost::storage`] — and `workerd`'s four
//! **statement-shape** limits, which every database it opens carries: 5
//! compound `SELECT` terms, 100 bound parameters, 100,000-byte statements and an
//! expression depth of 100, measured inside `workerd` by
//! `harness/workerd/src/probe.rs` (ADR-0079). The shim sets them when it opens
//! its database, and refuses to open at all on a Node that ignores them, so a
//! statement `workerd` would refuse is refused here too. `SQLITE_LIMIT_LENGTH`
//! is left at Node's default, because `workerd`'s differs by release and by
//! deployment.
//!
//! Two questions therefore still have *provisional* answers here, and they are
//! named rather than left for a reader to discover:
//!
//! * **What this store's per-value limits physically are.** No per-value wall
//!   is observable on this host at 8 MiB of payload, 16,384 tags or 8,192
//!   consecutive inserts, so the four ceilings the conformance fixture declares
//!   are this adapter's own **refusal policy**, seeded from Cloudflare's
//!   row cap when it was documented as 2 MB — not a search result. `crate`'s
//!   own documentation says so where a consumer lands, and
//!   `experiments/durable-object-limits/README.md` records the finding, beside
//!   the statement-shape walls the shim now enforces.
//! * **Whether an acknowledged write survives a real isolate restart.**
//!   [`DurableObjectHost::storage`] re-derives a binding off the same `state`,
//!   which is exactly what `Fixture::REOPEN` names and no more: process-level
//!   handle state is discarded and the durable rows are not. Tearing the isolate
//!   down and standing it back up is the stronger operation, and this host
//!   cannot perform it.
//!
//! **Who owns the difference.** A `workerd`-class runner — `wrangler`,
//! `miniflare` or `vitest-pool-workers` — inside `cargo xtask ci` is an
//! escalated **blocking finding**, recorded with its measured cost against
//! `every-rule-under-workerd` and `measured-store-limits` in this repository's
//! backlog, and it is ADR-0023's to settle (`project.md` names reconciling the
//! runbook's separate-CI-job shape with the initiative's same-run requirement as
//! that ADR's first job). Until it is settled, the honest sentence about this
//! crate's conformance run is the one the crate root states: every rule executes
//! on `wasm32-unknown-unknown` under `wasm-bindgen-test-runner` against a
//! `node:sqlite`-backed shim shipped here, and **not** under `workerd`.
//!
//! # Why `js_sys::eval` rather than a `#[wasm_bindgen]` snippet
//!
//! This workspace sets `unsafe_code = "forbid"`, and a `#[wasm_bindgen]`
//! `extern` block expands to `unsafe` code in the crate that writes it. Every
//! JS binding this crate uses therefore has to come from `worker`, `js-sys` or
//! `web-sys`, which write their own. `js_sys::eval` is an ordinary safe
//! function, so the shim is data rather than a new binding — and
//! `process.getBuiltinModule` reaches `node:sqlite` from an indirect `eval`,
//! where `require` is not in scope.

use worker::js_sys;
use worker::wasm_bindgen::{JsCast, JsValue};

use crate::js::JsHandle;
use crate::sql_storage::{SqlStorage, storage_from_durable_object_state};

/// One Durable Object's `state`, as JavaScript.
///
/// The shape is dictated by `worker-sys`, not chosen: `storage` and `sql` are
/// declared there as **getters** and `exec` as a `variadic` method, so the
/// object has to present exactly that or the binding reads `undefined`.
///
/// Two details make it faithful rather than merely working. Integers are read
/// as `BigInt` and then widened through `Number`, which is what a Durable
/// Object does and is the entire origin of the 2^53 ceiling — a stored
/// `9007199254740993` comes back as `9007199254740992`, and this crate reports
/// that rather than narrowing it. And `next()` yields row *objects* while
/// `raw()` yields arrays, which is the split the Workers cursor makes.
const DURABLE_OBJECT_STATE: &str = r"
(() => {
  const { DatabaseSync } = process.getBuiltinModule('node:sqlite');
  // workerd's four statement-shape walls, measured inside it by
  // harness/workerd/src/probe.rs. `length` is left at Node's default: workerd's
  // differs by release and by deployment, and nothing here depends on it.
  const walls = { compoundSelect: 5, variableNumber: 100, sqlLength: 100000, exprDepth: 100 };
  // One database carrying the walls. A function because a simulated bookmark
  // restore (below) opens a second one, and it must carry the same walls and
  // meet the same refusal.
  const open = () => {
    const opened = new DatabaseSync(':memory:', { limits: walls });
    // A Node too old for `limits` ignores the option silently and leaves SQLite's
    // defaults in place, which would turn every wall below back into a guess.
    for (const [name, value] of Object.entries(walls)) {
      if (opened.limits?.[name] !== value) {
        throw new Error(`node:sqlite did not apply the ${name} limit; this host needs a Node whose DatabaseSync supports limits`);
      }
    }
    return opened;
  };
  // `let`, because a simulated restore replaces it whole.
  let db = open();

  // A Durable Object hands integers back through a JS number. `node:sqlite`
  // hands them back as BigInt when asked to, which is the only way to read a
  // value SQLite stored above 2^53 at all; widening it here reproduces exactly
  // what Workers does to it on the way out.
  const widen = (value) => (typeof value === 'bigint' ? Number(value) : value);

  const scalar = (statement) => {
    const row = db.prepare(statement).get();
    return row === undefined ? 0 : Number(Object.values(row)[0]);
  };

  function makeCursor(names, rows, written) {
    let index = 0;
    const asObject = (row) => {
      const out = {};
      for (let i = 0; i < names.length; i += 1) { out[names[i]] = row[i]; }
      return out;
    };
    return {
      get columnNames() { return names.slice(); },
      get rowsRead() { return rows.length; },
      get rowsWritten() { return written; },
      next() {
        if (index >= rows.length) { return { done: true, value: undefined }; }
        const row = rows[index];
        index += 1;
        return { done: false, value: asObject(row) };
      },
      toArray() { return rows.slice(index).map(asObject); },
      one() {
        if (rows.length !== 1) { throw new Error('Expected exactly one row'); }
        return asObject(rows[0]);
      },
      raw() {
        return {
          next() {
            if (index >= rows.length) { return { done: true, value: undefined }; }
            const row = rows[index];
            index += 1;
            return { done: false, value: row };
          },
          [Symbol.iterator]() { return this; },
        };
      },
    };
  }

  const issued = [];
  let armed = null;

  const sql = {
    get databaseSize() { return scalar('PRAGMA page_count') * scalar('PRAGMA page_size'); },
    // Arms throws on the next `times` statements whose text contains `match`,
    // defaulting to exactly one. It is how a *transport* fault is constructed —
    // a throw the store never issued valid SQL for, which no SQL mechanism can
    // express — and then delivered down the production path, through `worker`'s
    // real bindings and this crate's real classifier.
    //
    // The count exists because one failure is not the only reachable shape: a
    // storage ceiling that fails an `INSERT` fails the compensating `DELETE`
    // beside it, and that pair is what `CloudflareEventStoreError::PartialBatch`
    // reports. A single-shot arming can never construct it.
    //
    // What this hook is deliberately **not** used for is CF-39's mid-batch
    // fault. That one is a real SQLite trigger on the `event` table, armed by
    // the conformance fixture — see `tests/support/mod.rs` — because a fault
    // that lives in this shim would evaporate the moment the runtime under the
    // adapter is swapped for `workerd`, taking the capability claim with it.
    armThrow(match, message, times) {
      armed = {
        match,
        message,
        left: times === undefined ? 1 : Number(times),
      };
    },
    // Every statement the adapter issued, in order. Read by
    // `statements()` below, which is how a test counts *how many times* the
    // adapter asked a question rather than only what it got back — the
    // difference between one ceiling per read and one per query item.
    get issuedStatements() { return issued.slice(); },
    // A point-in-time bookmark, simulated: a detached copy of the whole
    // database — every user table's rows, `sqlite_sequence` (the counter
    // `AUTOINCREMENT` hands positions out from), and the schema, triggers
    // included. The platform names a bookmark by an opaque string and restores
    // it at the object's next session; this shim hands back the copy and
    // restores it at once, so a test models the restart by binding fresh
    // handles afterwards.
    //
    // A copy in memory rather than `VACUUM INTO` a file, because the gate runs
    // this target on Windows too, where an open file cannot be unlinked.
    bookmark() {
      const schema = db.prepare(
        `SELECT type, name, sql FROM sqlite_schema WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid`,
      ).all();
      const rows = {};
      for (const entry of schema) {
        if (entry.type !== 'table') { continue; }
        const statement = db.prepare(`SELECT * FROM [${entry.name}]`);
        statement.setReadBigInts(true);
        statement.setReturnArrays(true);
        rows[entry.name] = {
          columns: statement.columns().map((column) => column.name),
          values: statement.all(),
        };
      }
      const counter = db.prepare(
        `SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'sqlite_sequence'`,
      ).get();
      let sequence = [];
      if (counter !== undefined) {
        const statement = db.prepare('SELECT name, seq FROM sqlite_sequence');
        statement.setReadBigInts(true);
        statement.setReturnArrays(true);
        sequence = statement.all();
      }
      return { schema, rows, sequence };
    },
    // Rolls the whole database back to `snapshot`, the way a restore rolls back
    // every table in the object at once. Tables first, then their rows, then
    // the position counter, and indexes and triggers last — after the data, so
    // a fault trigger cannot fire on the copy. `issued` and `armed` are this
    // shim's own state rather than the object's, and survive.
    restoreBookmark(snapshot) {
      const next = open();
      for (const entry of snapshot.schema) {
        if (entry.type === 'table') { next.exec(entry.sql); }
      }
      for (const [name, table] of Object.entries(snapshot.rows)) {
        if (table.values.length === 0) { continue; }
        const columns = table.columns.map((column) => `[${column}]`).join(', ');
        const marks = table.columns.map(() => '?').join(', ');
        const insert = next.prepare(`INSERT INTO [${name}] (${columns}) VALUES (${marks})`);
        for (const row of table.values) { insert.run(...row); }
      }
      const counter = next.prepare(
        `SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'sqlite_sequence'`,
      ).get();
      if (counter !== undefined) {
        next.exec('DELETE FROM sqlite_sequence');
        const insert = next.prepare('INSERT INTO sqlite_sequence (name, seq) VALUES (?, ?)');
        for (const [name, seq] of snapshot.sequence) { insert.run(name, seq); }
      }
      for (const entry of snapshot.schema) {
        if (entry.type !== 'table') { next.exec(entry.sql); }
      }
      db.close();
      db = next;
    },
    exec(query, ...bindings) {
      issued.push(query);
      if (armed !== null && query.includes(armed.match)) {
        const message = armed.message;
        armed.left -= 1;
        if (armed.left <= 0) { armed = null; }
        throw new Error(message);
      }
      let statement;
      try {
        statement = db.prepare(query);
      } catch (err) {
        // A Durable Object's `exec` accepts several statements at once; a
        // prepared statement does not. Falling back keeps the binding honest
        // for DDL that arrives as one blob.
        db.exec(query);
        return makeCursor([], [], 0);
      }
      statement.setReadBigInts(true);
      statement.setReturnArrays(true);
      const rows = statement.all(...bindings).map((row) => row.map(widen));
      const names = statement.columns().map((column) => column.name);
      const written = scalar('SELECT changes() AS changes');
      return makeCursor(names, rows, written);
    },
  };

  const storage = { get sql() { return sql; } };
  return { get storage() { return storage; } };
})()
";

/// One Durable Object, held so that its storage can be bound more than once.
///
/// The type exists for the one thing a bare [`SqlStorage`] cannot express: the
/// difference between *the object* and *a handle onto it*. Cloning a
/// `SqlStorage` aliases the same binding — same shared invalidation state, same
/// cursor generation — which is exactly right for a second handle and exactly
/// wrong for a **reopen**, where the whole point is that process-level state is
/// thrown away and the durable rows are not.
///
/// Holding the object's `state` value and re-deriving a binding from it on
/// demand is what makes both operations available from one place, and it is the
/// mechanism a fixture answers `REOPEN` `SUPPORTED` on: a Durable Object's
/// storage outlives its isolate, so discarding handle state and reading the
/// store again is something this runtime genuinely does, while restarting the
/// isolate from inside a test is not.
///
/// `Clone` aliases the object rather than standing up a second one, for the same
/// reason `SqlStorage`'s does. Two *fixture instances* must share nothing, so a
/// fixture builds a fresh host with [`DurableObjectHost::new`]; two handles onto
/// one object are what a clone and [`storage`](Self::storage) are for.
#[derive(Debug, Clone)]
pub struct DurableObjectHost {
    /// The object's `state`, kept live behind an `Rc`.
    ///
    /// [`JsHandle`] and not a bare `JsValue`: a real `JsValue` is `Send + Sync`
    /// on `wasm32` builds without `atomics`, so holding one directly is how this
    /// crate's central `!Send` property gets restored by accident and without a
    /// diagnostic.
    state: JsHandle,
}

impl DurableObjectHost {
    /// Stands up a fresh, isolated Durable Object.
    ///
    /// One call is one object: a new in-memory database nothing else can see,
    /// which is the isolation the conformance suite's own fixture contract asks
    /// for.
    ///
    /// # Panics
    ///
    /// If the shim fails to evaluate — because there is no JavaScript heap here
    /// at all (an ordinary host build, where every `worker` binding is a
    /// panicking stub), because the host is not Node, because it is too old
    /// for `node:sqlite`, or because its `node:sqlite` ignores the `limits`
    /// option and so cannot enforce `workerd`'s statement walls. There is
    /// nothing to recover to, and a test that silently ran against no storage,
    /// or against SQLite's far wider defaults, would be worse than a failure.
    #[must_use]
    pub fn new() -> Self {
        let state: JsValue = js_sys::eval(DURABLE_OBJECT_STATE)
            .expect("the Durable Object shim evaluates on a Node host with `node:sqlite`");
        Self {
            state: JsHandle::new(state),
        }
    }

    /// Binds this object's SQL storage, through the production path.
    ///
    /// `worker::State::from(DurableObjectState)` → `state.storage().sql()`, the
    /// same two calls a `#[durable_object]` class makes. Each call returns a
    /// **fresh** binding onto the **same** durable storage, which is what makes
    /// this the reopen seam: the returned handle carries none of the previous
    /// one's process-level state, and the rows are untouched.
    ///
    /// # Panics
    ///
    /// If the retained value is not a Durable Object `state`, which can only
    /// happen if this type was constructed some other way.
    #[must_use]
    pub fn storage(&self) -> SqlStorage {
        storage_from_durable_object_state(self.state.as_js().clone())
    }
}

impl Default for DurableObjectHost {
    fn default() -> Self {
        Self::new()
    }
}

/// A fresh, isolated Durable Object's SQL storage.
///
/// [`DurableObjectHost::new`] followed by [`DurableObjectHost::storage`], for
/// callers that want one handle and never a second binding. Cloning the returned
/// [`SqlStorage`] aliases it, which is the other half of the fixture contract —
/// one instance, many handles.
///
/// # Panics
///
/// [`DurableObjectHost::new`]'s, unchanged.
#[must_use]
pub fn durable_object() -> SqlStorage {
    DurableObjectHost::new().storage()
}

/// Arms one throw, on the next statement whose text contains `matching`.
///
/// This is how a test *constructs* a **transport** fault — `new Error(message)`
/// thrown out of the binding for a statement the store issued perfectly well —
/// and then delivers it down the production path: through `worker`'s real
/// `wasm-bindgen` externs, into
/// [`SqlError::from_worker`](crate::sql_storage::SqlError), and out through this
/// crate's own classification. Nothing is mocked between the throw and the
/// caller.
///
/// **It is not how CF-39's mid-batch fault is armed**, and the difference is
/// load-bearing rather than stylistic. A capability the conformance suite
/// certifies must rest on a mechanism that belongs to the *store*, not to the
/// host this crate ships for its own tests: the fixture arms that one with a
/// real SQLite trigger on the `event` table, which survives a swap of the
/// runtime underneath it. What is left here is the class of fault SQL cannot
/// express at all — a binding that throws where the statement was valid — which
/// is exactly what this crate's classifier tests need and nothing else can
/// produce.
///
/// One arming is one throw: it disarms as it fires, so the statement that
/// follows behaves normally and a test can show the same store both failing and
/// succeeding.
///
/// # Panics
///
/// If the handle is not one of this module's shims, which means the caller built
/// the storage some other way.
pub fn arm_throw(sql: &SqlStorage, matching: &str, message: &str) {
    arm(sql, matching, message, 1);
}

/// Arms `times` consecutive throws on statements whose text contains `matching`.
///
/// The generalisation of [`arm_throw`], and it exists for one reachable state
/// that a single throw cannot construct: a batch whose write fails **and** whose
/// compensating discard fails too, which is what
/// [`CloudflareEventStoreError::PartialBatch`](crate::CloudflareEventStoreError)
/// reports. Both statements name the same table, so one substring arms both.
///
/// # Panics
///
/// If the handle is not one of this module's shims, which means the caller built
/// the storage some other way.
pub fn arm_throws(sql: &SqlStorage, matching: &str, message: &str, times: u32) {
    arm(sql, matching, message, times);
}

/// The one call every arming above goes through.
///
/// `call3` rather than `Function::apply` over an array: the shim's hook takes
/// three arguments, which is exactly where `js_sys`'s positional helpers stop.
/// The fourth parameter this once carried — *skip k matching statements, then
/// throw* — went with the mechanism it existed for, when CF-39's mid-batch fault
/// moved out of this shim and into a real SQLite trigger the fixture arms.
fn arm(sql: &SqlStorage, matching: &str, message: &str, times: u32) {
    let hook = sql
        .handle()
        .property("armThrow")
        .expect("reading the arming hook does not throw")
        .expect("this module's shim always carries the hook");
    let hook: js_sys::Function = hook
        .as_js()
        .clone()
        .dyn_into()
        .expect("the arming hook is a function");
    hook.call3(
        sql.handle().as_js(),
        &JsValue::from_str(matching),
        &JsValue::from_str(message),
        &JsValue::from_f64(f64::from(times)),
    )
    .expect("arming a throw does not itself throw");
}

/// A snapshot of one object's whole database, as a platform bookmark names one.
///
/// A newtype over the shim's snapshot rather than a bare `JsValue`, so that only
/// a value [`bookmark`] produced can be handed to [`restore_bookmark`].
#[cfg(all(test, target_arch = "wasm32"))]
#[derive(Debug)]
pub(crate) struct Bookmark(JsHandle);

/// Takes a bookmark of the object `sql` is bound to: every table's rows, the
/// `AUTOINCREMENT` counter and the schema, triggers included.
///
/// # Panics
///
/// If the handle is not one of this module's shims.
#[cfg(all(test, target_arch = "wasm32"))]
pub(crate) fn bookmark(sql: &SqlStorage) -> Bookmark {
    let snapshot = hook(sql, "bookmark")
        .call0(sql.handle().as_js())
        .expect("taking a bookmark does not throw");
    Bookmark(JsHandle::new(snapshot))
}

/// Rolls the object `sql` is bound to back to `bookmark`, the way a
/// point-in-time restore rolls back every table in a Durable Object at once.
///
/// The platform applies a restore at the object's next session; this applies it
/// immediately, and every existing binding onto the object sees the restored
/// database. A test models the restart by building fresh handles afterwards.
/// Borrowed, because a bookmark can be restored more than once.
///
/// # Panics
///
/// If the handle is not one of this module's shims, or the restore throws.
#[cfg(all(test, target_arch = "wasm32"))]
pub(crate) fn restore_bookmark(sql: &SqlStorage, bookmark: &Bookmark) {
    hook(sql, "restoreBookmark")
        .call1(sql.handle().as_js(), bookmark.0.as_js())
        .expect("restoring a bookmark does not throw");
}

/// The shim's method `name`, as a callable function.
#[cfg(all(test, target_arch = "wasm32"))]
fn hook(sql: &SqlStorage, name: &str) -> js_sys::Function {
    sql.handle()
        .property(name)
        .expect("reading a shim hook does not throw")
        .expect("this module's shim carries the hook")
        .as_js()
        .clone()
        .dyn_into()
        .expect("the hook is a function")
}

/// Every statement this object has been asked to run, oldest first.
///
/// Read off the shim's own log through the public `SqlStorage::handle`, so a
/// test can assert on *how many times* the adapter asked a question — the
/// difference between one ceiling capture per `read` and one per `QueryItem` is
/// invisible in the rows that come back and obvious here.
///
/// # Panics
///
/// If the handle is not one of this module's shims, which means the caller built
/// the storage some other way.
pub fn statements(sql: &SqlStorage) -> Vec<String> {
    let log = sql
        .handle()
        .property("issuedStatements")
        .expect("reading the log does not throw")
        .expect("this module's shim always carries a log");
    log.as_js()
        .clone()
        .dyn_into::<js_sys::Array>()
        .expect("the log is an array")
        .iter()
        .filter_map(|value| value.as_string())
        .collect()
}

// Appended last, so no cited line above moves.
#[cfg(all(test, target_arch = "wasm32"))]
impl DurableObjectHost {
    /// The object's `state`, for the transaction tests (#108, #555), which
    /// reach `state.storage` to install and call `transactionSync`.
    pub(crate) const fn state(&self) -> &JsHandle {
        &self.state
    }

    /// The object's `state` as the raw `DurableObjectState` a
    /// `#[durable_object]` class's `State::_inner` hands back, for the ingest
    /// store's public constructors (#108 part E). A second reference to the
    /// same JavaScript object.
    pub(crate) fn object_state(&self) -> worker::worker_sys::DurableObjectState {
        self.state.as_js().clone().unchecked_into()
    }
}
