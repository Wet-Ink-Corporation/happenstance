//! A [`Query`], as the SQL that finds the positions it matches.
//!
//! One builder serves the append condition and the read. Both ask which
//! positions in a [`Window`] match, and differ only in what they do with the
//! answer: a condition wants the highest, a read wants one page of rows.
//!
//! The shape is `happenstance-sqlite`'s: each query item is one `SELECT`, the
//! items are joined with `UNION`, and an item with tags starts from its rarest
//! tag and checks the others with `EXISTS`. A query too wide for one statement
//! becomes several, whose answers the caller merges.

use std::collections::{BTreeSet, HashMap};

use happenstance_core::{Query, QueryItem};
use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};

/// How many query items one statement may carry. SQLite refuses a compound
/// `SELECT` of more than 500 terms.
pub(crate) const MAX_ITEMS_PER_STATEMENT: usize = 400;

/// How many values one statement may bind. SQLite's own limit is 32,766.
pub(crate) const MAX_PARAMETERS_PER_STATEMENT: usize = 30_000;

/// The two values every item binds for its [`Window`].
const WINDOW_PARAMETERS: usize = 2;

/// An inclusive range of positions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window {
    /// The lowest position in it.
    pub(crate) lo: i64,
    /// The highest position in it.
    pub(crate) hi: i64,
}

/// Which end of a [`Window`] a page starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    /// Lowest position first.
    Forwards,
    /// Highest position first.
    Backwards,
}

impl Direction {
    const fn sql(self) -> &'static str {
        match self {
            Self::Forwards => "ASC",
            Self::Backwards => "DESC",
        }
    }
}

/// SQL and the values it binds, in order.
#[derive(Debug)]
pub(crate) struct Bound {
    /// The statement.
    pub(crate) sql: String,
    /// Its values.
    pub(crate) params: Vec<Value>,
}

/// How many events carry each tag, for choosing which tag to start from.
#[derive(Debug, Default)]
pub(crate) struct TagCounts(HashMap<String, i64>);

impl TagCounts {
    /// Reads the counts `query` needs: none, unless an item has two tags or
    /// more, because one tag leaves nothing to choose.
    ///
    /// # Errors
    ///
    /// SQLite failed.
    pub(crate) fn read_for(connection: &Connection, query: &Query) -> rusqlite::Result<Self> {
        let wanted: BTreeSet<&str> = query
            .items()
            .unwrap_or_default()
            .iter()
            .filter(|item| item.tags().len() > 1)
            .flat_map(|item| item.tags().iter().map(happenstance_core::Tag::as_str))
            .collect();
        let wanted: Vec<&str> = wanted.into_iter().collect();
        let mut counts = HashMap::with_capacity(wanted.len());
        for batch in wanted.chunks(MAX_PARAMETERS_PER_STATEMENT) {
            let mut statement = connection.prepare(&format!(
                "SELECT tag, events FROM tag_cardinality WHERE tag IN ({})",
                placeholders(batch.len())
            ))?;
            let mut rows = statement.query(params_from_iter(batch))?;
            while let Some(row) = rows.next()? {
                counts.insert(row.get(0)?, row.get(1)?);
            }
        }
        Ok(Self(counts))
    }

    /// The item's tags, rarest first. A tag with no count is on no event.
    fn rarest_first<'q>(&self, item: &'q QueryItem) -> Vec<&'q str> {
        let mut tags: Vec<&str> = item
            .tags()
            .iter()
            .map(happenstance_core::Tag::as_str)
            .collect();
        tags.sort_by_key(|tag| self.0.get(*tag).copied().unwrap_or(0));
        tags
    }
}

/// Statements that each answer the highest matching position in `window`, or
/// `NULL`. The answer for the query is the highest of theirs.
pub(crate) fn highest(query: &Query, counts: &TagCounts, window: Window) -> Vec<Bound> {
    positions(query, counts, window)
        .into_iter()
        .map(|Bound { sql, params }| Bound {
            sql: format!("SELECT max(position) FROM ({sql})"),
            params,
        })
        .collect()
}

/// Statements that each read up to `budget` matching rows from `window`.
///
/// Two statements can both return a row, so the caller sorts, removes the
/// repeats and keeps the first `budget`.
pub(crate) fn pages(
    query: &Query,
    counts: &TagCounts,
    window: Window,
    direction: Direction,
    budget: i64,
    columns: &str,
) -> Vec<Bound> {
    let order = direction.sql();
    positions(query, counts, window)
        .into_iter()
        .map(|Bound { sql, mut params }| {
            params.push(Value::Integer(budget));
            Bound {
                sql: format!(
                    "SELECT {columns} FROM event WHERE position IN \
                     ({sql} ORDER BY position {order} LIMIT ?) ORDER BY position {order}"
                ),
                params,
            }
        })
        .collect()
}

/// Statements that between them select every matching position in `window`.
fn positions(query: &Query, counts: &TagCounts, window: Window) -> Vec<Bound> {
    let Some(items) = query.items() else {
        let mut all = Bound {
            sql: String::from("SELECT position FROM event"),
            params: Vec::new(),
        };
        within(&mut all, "WHERE position", window);
        return vec![all];
    };
    statements_of(items)
        .into_iter()
        .map(|items| {
            let mut statement = Bound {
                sql: String::new(),
                params: Vec::new(),
            };
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    statement.sql.push_str(" UNION ");
                }
                select_item(&mut statement, item, counts, window);
            }
            statement
        })
        .collect()
}

/// Splits the items so that no statement passes either limit.
///
/// An item that is too wide on its own still gets a statement: SQLite then
/// refuses it by name, where leaving it out would change the query's answer.
/// SQLite refuses one with about a thousand tags too, because it allows an
/// expression a depth of 1,000.
fn statements_of(items: &[QueryItem]) -> Vec<&[QueryItem]> {
    let mut statements = Vec::new();
    let mut rest = items;
    while !rest.is_empty() {
        // One is kept back for the page's `LIMIT`.
        let mut left = MAX_PARAMETERS_PER_STATEMENT.saturating_sub(1);
        let fitting = rest
            .iter()
            .take(MAX_ITEMS_PER_STATEMENT)
            .take_while(|item| {
                let cost = item.tags().len() + item.types().len() + WINDOW_PARAMETERS;
                match left.checked_sub(cost) {
                    Some(after) => {
                        left = after;
                        true
                    }
                    None => false,
                }
            })
            .count()
            .max(1);
        let (statement, after) = rest.split_at_checked(fitting).unwrap_or((rest, &[]));
        statements.push(statement);
        rest = after;
    }
    statements
}

/// Adds one item's `SELECT`.
fn select_item(statement: &mut Bound, item: &QueryItem, counts: &TagCounts, window: Window) {
    let tags = counts.rarest_first(item);
    let Some((rarest, others)) = tags.split_first() else {
        statement.sql.push_str("SELECT position FROM event");
        within(statement, "WHERE position", window);
        of_types(statement, "event_type", item);
        return;
    };
    statement
        .sql
        .push_str("SELECT seed.position AS position FROM event_tag AS seed WHERE seed.tag = ?");
    statement.params.push(Value::Text((*rarest).to_owned()));
    of_types(statement, "seed.event_type", item);
    within(statement, "AND seed.position", window);
    for tag in others {
        statement.sql.push_str(
            " AND EXISTS (SELECT 1 FROM event_tag AS other \
             WHERE other.tag = ? AND other.position = seed.position)",
        );
        statement.params.push(Value::Text((*tag).to_owned()));
    }
}

/// Adds `prefix BETWEEN ? AND ?` for the window.
fn within(statement: &mut Bound, prefix: &str, window: Window) {
    statement.sql.push(' ');
    statement.sql.push_str(prefix);
    statement.sql.push_str(" BETWEEN ? AND ?");
    statement.params.push(Value::Integer(window.lo));
    statement.params.push(Value::Integer(window.hi));
}

/// Adds the item's event types, if it names any.
fn of_types(statement: &mut Bound, column: &str, item: &QueryItem) {
    let types = item.types();
    if types.is_empty() {
        return;
    }
    statement.sql.push_str(" AND ");
    statement.sql.push_str(column);
    statement.sql.push_str(" IN (");
    statement.sql.push_str(&placeholders(types.len()));
    statement.sql.push(')');
    statement.params.extend(
        types
            .iter()
            .map(|event_type| Value::Text(event_type.as_str().to_owned())),
    );
}

/// `?,?,?` for `count` values.
pub(crate) fn placeholders(count: usize) -> String {
    vec!["?"; count].join(",")
}

#[cfg(test)]
mod tests {
    use happenstance_core::{Query, QueryItem, Tag, Tags};

    use super::{Direction, MAX_ITEMS_PER_STATEMENT, TagCounts, Window, highest, pages};

    fn item(tags: usize, prefix: &str) -> QueryItem {
        let tags: Tags = (0..tags)
            .map(|n| Tag::new(format!("{prefix}:{n}")).expect("a valid tag"))
            .collect();
        QueryItem::tagged(tags).expect("an item with a tag")
    }

    const WHOLE: Window = Window {
        lo: 1,
        hi: i64::MAX,
    };

    /// Rejects a partition that counts items and forgets what each one binds.
    #[test]
    fn every_statement_binds_what_it_names_and_stays_under_the_limits() {
        let wide = (0..900).map(|n| item(100, &format!("wide{n}")));
        let narrow = (0..900).map(|n| item(1, &format!("narrow{n}")));
        let query = Query::from_items(wide.chain(narrow)).expect("a query with items");

        let plan = pages(
            &query,
            &TagCounts::default(),
            WHOLE,
            Direction::Forwards,
            10,
            "position",
        );

        assert!(plan.len() > 1, "one statement cannot carry this query");
        for statement in plan {
            assert_eq!(
                statement.sql.matches('?').count(),
                statement.params.len(),
                "a statement binds a value it has no place for, or the reverse"
            );
            assert!(statement.params.len() <= super::MAX_PARAMETERS_PER_STATEMENT);
            assert!(statement.sql.matches(" UNION ").count() < MAX_ITEMS_PER_STATEMENT);
        }
    }

    /// Rejects a builder that starts from the first tag in the query, which
    /// for a common tag is most of the log.
    #[test]
    fn an_item_starts_from_its_rarest_tag() {
        let counts = TagCounts([("k:0".to_owned(), 900), ("k:1".to_owned(), 2)].into());

        let plan = highest(&Query::from_item(item(2, "k")), &counts, WHOLE);

        let [statement] = plan.as_slice() else {
            panic!("one item is one statement, got {plan:?}")
        };
        assert_eq!(
            statement.params.first(),
            Some(&rusqlite::types::Value::Text("k:1".to_owned()))
        );
    }
}
