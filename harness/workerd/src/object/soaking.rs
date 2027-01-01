//! The `/soak/...` routes (#559): `migrate`, `append`, `page` and `count`.
//!
//! - `append?type=<t>&tag=<a>&tag=<b>[&guard=<tag>[&after=<position>]]`, a
//!   `POST` whose body is one payload to a line. Answers `landed <position>`,
//!   `violated` or `full`.
//! - `page?limit=<n>[&tag=<t>][&after=<position>|&backwards]` answers the
//!   events, one to a line.
//! - `count[?tag=<t>]` reads everything and answers how many.
//!
//! Status codes: 200 done, 400 a bad parameter, 404 an unknown route, 500 the
//! store failed.

use happenstance_cloudflare::{CloudflareEventStore, SqlStorage};
use happenstance_core::{SequencePosition, Tag, Tags};
use worker::{Request, Response, Result, State, Url};

use crate::soak::{self, Appended, Batch, Guard, Order, Window};

/// `migrate`, `append`, `page` or `count`, over the object `state` belongs to.
pub(super) async fn run(state: &State, route: &str, mut req: Request) -> Result<Response> {
    let store = CloudflareEventStore::new(SqlStorage::from_state(state));
    let url = req.url()?;
    match route {
        "migrate" => match store.migrate() {
            Ok(()) => Response::ok("migrated"),
            Err(err) => Response::error(err.to_string(), 500),
        },
        "append" => {
            let body = req.text().await?;
            append(&store, &url, &body).await
        }
        "page" => page(&store, &url).await,
        "count" => {
            let Ok(tag) = tag(&url, "tag") else {
                return Response::error("tag= is not a tag", 400);
            };
            match soak::count(&store, tag).await {
                Ok(events) => Response::ok(events.to_string()),
                Err(err) => Response::error(err.to_string(), 500),
            }
        }
        other => Response::error(format!("no soak route {other}"), 404),
    }
}

async fn append(store: &CloudflareEventStore, url: &Url, body: &str) -> Result<Response> {
    let Some(event_type) = text(url, "type") else {
        return Response::error("type= is required", 400);
    };
    let tags = url
        .query_pairs()
        .filter(|(key, _)| key == "tag")
        .map(|(_, value)| Tag::new(value))
        .collect::<core::result::Result<Tags, _>>();
    let (Ok(tags), Ok(guard), Ok(after)) = (tags, tag(url, "guard"), after(url)) else {
        return Response::error("tag=, guard= or after= is malformed", 400);
    };
    let batch = Batch {
        event_type: &event_type,
        tags,
        payloads: body,
        guard: guard.map(|tag| Guard { tag, after }),
    };
    match soak::append(store, batch).await {
        Ok(Appended::Landed(last)) => Response::ok(format!("landed {last}")),
        Ok(Appended::Violated) => Response::ok("violated"),
        Ok(Appended::Full) => Response::ok("full"),
        Err(err) => Response::error(err.to_string(), 500),
    }
}

async fn page(store: &CloudflareEventStore, url: &Url) -> Result<Response> {
    let limit = text(url, "limit").and_then(|limit| limit.parse().ok());
    let (Some(limit), Ok(tag), Ok(after)) = (limit, tag(url, "tag"), after(url)) else {
        return Response::error("limit=, tag= or after= is malformed", 400);
    };
    let order = match (after, text(url, "backwards")) {
        (after, None) => Order::Forwards { after },
        (None, Some(_)) => Order::Backwards,
        (Some(_), Some(_)) => {
            return Response::error("after= and backwards exclude each other", 400);
        }
    };
    let window = Window { tag, order, limit };
    match soak::page(store, window).await {
        Ok(lines) => Response::ok(lines),
        Err(err) => Response::error(err.to_string(), 500),
    }
}

/// The first `name=`, decoded.
fn text(url: &Url, name: &str) -> Option<String> {
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// A parameter was given and cannot be read.
#[derive(Debug)]
struct Malformed;

fn tag(url: &Url, name: &str) -> core::result::Result<Option<Tag>, Malformed> {
    text(url, name)
        .map(|tag| Tag::new(tag).map_err(|_| Malformed))
        .transpose()
}

fn after(url: &Url) -> core::result::Result<Option<SequencePosition>, Malformed> {
    text(url, "after")
        .map(|after| soak::position(&after).ok_or(Malformed))
        .transpose()
}
