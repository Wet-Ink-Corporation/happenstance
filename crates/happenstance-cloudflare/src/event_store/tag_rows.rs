//! The `event_tag` rows of a batch, in a few statements rather than one each
//! (#563).
//!
//! Every call into `sql.exec` crosses from wasm into JavaScript and prepares a
//! statement, and that crossing is most of what a small row costs. So the rows
//! travel as one JSON parameter and SQLite unpacks them, as a query's tags
//! already do (`query_sql`). A multi-row `VALUES` would also be one statement,
//! but three parameters a row meets `workerd`'s wall of 100 at the 34th tag.

use happenstance_core::{Event, SequencePosition, Tag};

use super::position_as_i64;
use crate::namespace::Tables;
use crate::query_sql::{json_array, push_json_string};

/// The length, in bytes, at which one parameter is closed: 1 MiB.
///
/// The wall is the longest string `workerd` binds: about 8 MB, and about 2 MB in
/// the releases this was set for. An event is never split, so a parameter overshoots
/// by at most one event's tags: 1,024 of 255 bytes, each byte escaped, is about
/// 525 KB. Measured in `experiments/durable-object-limits/`.
pub(super) const PARAMETER_LEN: usize = 1024 * 1024;

/// The statement one parameter of [`parameters`] is bound to.
///
/// An element of the parameter is `[position, type, [tag, …]]`, so an event's
/// position and type travel once however many tags it has. They are also **read**
/// once: `event` is materialised, because a plain join evaluates them again for
/// every tag, each time over the event's whole JSON, and that is quadratic in
/// the tags of one event.
pub(super) fn insert_sql(tables: &Tables) -> String {
    format!(
        "INSERT INTO {} (tag, position, event_type) \
         WITH event AS MATERIALIZED (\
         SELECT value ->> 0 AS position, value ->> 1 AS event_type, value -> 2 AS tags \
         FROM json_each(?)) \
         SELECT tag.value, event.position, event.event_type \
         FROM event, json_each(event.tags) AS tag",
        tables.event_tag
    )
}

/// The parameters carrying every tag of `events`, in order, each closed once it
/// reaches `len` bytes. None for a batch with no tags.
///
/// Lazy, so that a batch of many large parameters holds one at a time.
pub(super) fn parameters<'a>(
    events: &'a [Event],
    positions: &'a [SequencePosition],
    len: usize,
) -> impl Iterator<Item = String> + 'a {
    let mut tagged = events
        .iter()
        .zip(positions)
        .filter(|(event, _)| !event.tags().is_empty());
    core::iter::from_fn(move || {
        let mut out = String::new();
        while out.len() < len
            && let Some((event, position)) = tagged.next()
        {
            out.push(if out.is_empty() { '[' } else { ',' });
            push_event(&mut out, event, *position);
        }
        if out.is_empty() {
            return None;
        }
        out.push(']');
        Some(out)
    })
}

/// Appends one event's element.
fn push_event(out: &mut String, event: &Event, position: SequencePosition) {
    out.push('[');
    out.push_str(&position_as_i64(position).to_string());
    out.push(',');
    push_json_string(out, event.event_type().as_str());
    out.push(',');
    out.push_str(&json_array(event.tags().iter().map(Tag::as_str)));
    out.push(']');
}

#[cfg(test)]
mod tests {
    use happenstance_core::{Event, SequencePosition, Tag, Tags};

    use super::{PARAMETER_LEN, parameters};

    fn event(event_type: &str, tags: &[&str]) -> Event {
        let tags: Tags = tags
            .iter()
            .map(|tag| Tag::new(*tag).expect("a valid tag"))
            .collect();
        Event::new(event_type.to_owned(), Vec::new())
            .expect("a valid type")
            .with_tags(tags)
    }

    fn positions(count: u64) -> Vec<SequencePosition> {
        (1..=count)
            .map(|position| SequencePosition::new(position * 10).expect("not zero"))
            .collect()
    }

    #[test]
    fn an_event_carries_its_position_and_type_once() {
        let events = [
            event("Paid", &["order:1", "shop:2"]),
            event("Quiet", &[]),
            event("Sent", &["order:1"]),
        ];
        let rendered: Vec<String> = parameters(&events, &positions(3), PARAMETER_LEN).collect();
        assert_eq!(
            rendered,
            [r#"[[10,"Paid",["order:1","shop:2"]],[30,"Sent",["order:1"]]]"#]
        );
    }

    #[test]
    fn a_batch_with_no_tags_has_no_parameter() {
        let events = [event("Quiet", &[]), event("Quiet", &[])];
        assert_eq!(parameters(&events, &positions(2), PARAMETER_LEN).count(), 0);
    }

    #[test]
    fn a_parameter_closes_at_its_length_and_never_inside_an_event() {
        let events: Vec<Event> = (0..5).map(|_| event("T", &["a", "b"])).collect();
        let rendered: Vec<String> = parameters(&events, &positions(5), 20).collect();
        assert_eq!(
            rendered,
            [
                r#"[[10,"T",["a","b"]],[20,"T",["a","b"]]]"#,
                r#"[[30,"T",["a","b"]],[40,"T",["a","b"]]]"#,
                r#"[[50,"T",["a","b"]]]"#,
            ]
        );
    }

    #[test]
    fn the_widest_event_leaves_a_parameter_under_the_platforms_wall() {
        // Every byte a quote, so every byte escapes to two.
        let tags: Vec<String> = (0..1024_u32)
            .map(|tag| format!("{:\"<255}", format!("{tag:04}:")))
            .collect();
        let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
        let wide = event("T", &tags);
        let events: Vec<Event> = (0..4).map(|_| wide.clone()).collect();
        for parameter in parameters(&events, &positions(4), PARAMETER_LEN) {
            assert!(parameter.len() < 2_000_000, "{} bytes", parameter.len());
        }
    }
}
