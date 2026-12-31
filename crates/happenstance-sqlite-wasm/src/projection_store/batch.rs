//! A commit's read-model statements, before they run.

use std::cell::RefCell;
use std::rc::Weak;

use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};

/// The statements one commit will run, in order.
///
/// A list and not an open transaction. An open transaction would stay open
/// while the projection waits for something, and every other store in the worker
/// would find the file locked until it ended.
///
/// Only [`begin`](happenstance_core::ProjectionStore::begin) makes one, and only
/// the store that made it, or a clone of that store, accepts it.
#[derive(Debug)]
pub struct BrowserBatch {
    statements: Vec<Statement>,
    /// The connection of the store that began this. It is held weakly, so a
    /// batch left lying about does not keep the file open.
    pub(super) began_on: Weak<RefCell<Connection>>,
}

#[derive(Debug)]
struct Statement {
    sql: String,
    params: Vec<Value>,
}

impl BrowserBatch {
    pub(super) const fn new(began_on: Weak<RefCell<Connection>>) -> Self {
        Self {
            statements: Vec::new(),
            began_on,
        }
    }

    /// Queues a statement, with one value for each of its placeholders.
    ///
    /// The statement is `&'static str` so that it has to be written in the
    /// source. One put together from event data would let an event run SQL of
    /// its own:
    ///
    /// ```
    /// use happenstance_sqlite_wasm::BrowserBatch;
    /// use happenstance_sqlite_wasm::rusqlite::types::Value;
    ///
    /// fn close(batch: &mut BrowserBatch, account: &str) {
    ///     batch.push(
    ///         "DELETE FROM balance WHERE account = ?1",
    ///         [Value::Text(account.to_owned())],
    ///     );
    /// }
    /// ```
    ///
    /// ```compile_fail,E0308
    /// use happenstance_sqlite_wasm::BrowserBatch;
    /// use happenstance_sqlite_wasm::rusqlite::types::Value;
    ///
    /// fn close(batch: &mut BrowserBatch, account: &str) {
    ///     batch.push(
    ///         format!("DELETE FROM balance WHERE account = '{account}'"),
    ///         core::iter::empty::<Value>(),
    ///     );
    /// }
    /// ```
    ///
    /// Too few values or too many fail the commit, and then nothing in it is
    /// written.
    pub fn push(&mut self, sql: &'static str, params: impl IntoIterator<Item = Value>) {
        self.push_raw_sql(sql, params);
    }

    /// Queues a statement whose text was built at run time.
    ///
    /// For a statement whose shape depends on the data, such as an `IN (…)` list
    /// as long as the keys it has to match. **Build the placeholders, and never
    /// put a value in the text**: the caller has to keep the promise that
    /// [`push`](Self::push) makes the compiler keep.
    pub fn push_raw_sql(
        &mut self,
        sql: impl Into<String>,
        params: impl IntoIterator<Item = Value>,
    ) {
        self.statements.push(Statement {
            sql: sql.into(),
            params: params.into_iter().collect(),
        });
    }

    /// How many statements are queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.statements.len()
    }

    /// Whether none is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }

    /// Runs every statement in the caller's transaction.
    ///
    /// # Errors
    ///
    /// SQLite refused one. The caller then leaves without its commit.
    pub(super) fn run(&self, connection: &Connection) -> rusqlite::Result<()> {
        for statement in &self.statements {
            connection.execute(&statement.sql, params_from_iter(&statement.params))?;
        }
        Ok(())
    }
}
