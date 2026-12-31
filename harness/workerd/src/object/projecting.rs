//! The `/projection-rule/...` and `/projection-case/...` routes (#453).
//!
//! Status codes: 200 the rule ran or the case holds, 404 an unknown name, 422 a
//! case that does not hold, 500 a harness fault. A failing rule panics, which
//! rejects the request.

use worker::{Response, Result, State};

use super::{answer, judged};
use crate::incarnation::Incarnation;
use crate::projection;
use crate::projection::cases::Case;

/// The object-side context a projection request runs in.
#[derive(Debug)]
pub(super) struct Projecting<'a> {
    pub(super) state: &'a State,
    pub(super) incarnation: Incarnation,
}

impl Projecting<'_> {
    /// `projection-rule` or `projection-case`, with the name it is given.
    pub(super) async fn run(&self, route: &str, name: &str) -> Result<Response> {
        match route {
            "projection-rule" => {
                let outcome = projection::run(self.state, name).await;
                self.state.storage().delete_all().await?;
                answer(outcome)
            }
            "projection-case" => self.case(name).await,
            other => Response::error(format!("no projection route {other}"), 404),
        }
    }

    async fn case(&self, name: &str) -> Result<Response> {
        let Some(case) = Case::parse(name) else {
            return Response::error(format!("no projection case {name}"), 404);
        };
        let verdict = case.run(self.state).await?;
        if case.is_last_on_its_object() {
            self.state.storage().delete_all().await?;
        }
        let mut response = judged(verdict)?;
        // The runner compares the two halves' instances.
        response
            .headers_mut()
            .set("x-incarnation", &self.incarnation.to_string())?;
        Ok(response)
    }
}
