//! The service over a real socket, on the in-memory store.
//!
//! Memory because CI's gate has no database. `router` takes any store, so the
//! handlers and the status codes here are the ones Postgres is served with.
//!
//! # Why the tests live in `mod service`
//!
//! `xtask/src/proof.rs` matches fully-qualified test names out of `cargo test
//! -- --list`, and a bare top-level test lists without a module prefix and
//! would never match its row.

#[cfg(test)]
mod service {
    use std::net::SocketAddr;
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use std::time::Duration;

    use happenstance::futures_core::Stream;
    use happenstance::{
        AppendCondition, AppendError, ConditionViolated, Event, EventId, MemoryEventStore, Query,
        ReadOptions, SendEventStore, SequencePosition, SequencedEvent,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::{JoinHandle, JoinSet};

    /// Far above what an answer from this process takes, so that a hang is a
    /// failure and not a stuck job.
    const PATIENCE: Duration = Duration::from_secs(30);

    /// The service on a free port, stopped when the test ends.
    struct Service {
        address: SocketAddr,
        server: JoinHandle<()>,
    }

    impl Drop for Service {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    impl Service {
        async fn over<S>(store: S) -> Self
        where
            S: SendEventStore<Error: Send + Sync> + Send + Sync + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .expect("a free port on this machine");
            let address = listener.local_addr().expect("a bound address");
            let router = stock_over_axum::router(store);
            let server = tokio::spawn(async move {
                axum::serve(listener, router).await.expect("it serves");
            });
            Self { address, server }
        }

        async fn get(&self, path: &str) -> (u16, String) {
            exchange(self.address, format!("GET {path} HTTP/1.1\r\n"), "").await
        }

        async fn post(&self, path: &str, body: &str) -> (u16, String) {
            post(self.address, path, body).await
        }
    }

    async fn post(address: SocketAddr, path: &str, body: &str) -> (u16, String) {
        let head = format!(
            "POST {path} HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
        exchange(address, head, body).await
    }

    /// One request on a connection of its own: the status, and the body.
    ///
    /// Written by hand so the example needs no HTTP client. `Connection: close`
    /// is what lets it read to the end instead of counting bytes.
    async fn exchange(address: SocketAddr, head: String, body: &str) -> (u16, String) {
        let request = format!("{head}Host: test\r\nConnection: close\r\n\r\n{body}");
        let answer = tokio::time::timeout(PATIENCE, async {
            let mut stream = TcpStream::connect(address).await?;
            stream.write_all(request.as_bytes()).await?;
            let mut answer = String::new();
            stream.read_to_string(&mut answer).await?;
            Ok::<_, std::io::Error>(answer)
        })
        .await
        .expect("an answer in time")
        .expect("an answer");
        let status = answer
            .split(' ')
            .nth(1)
            .and_then(|status| status.parse().ok())
            .expect("a status line");
        let (_, body) = answer.split_once("\r\n\r\n").expect("a body");
        (status, body.to_owned())
    }

    /// Rejects a query that folds other products' events, and a refusal that
    /// leaves something behind.
    #[tokio::test]
    async fn a_command_is_seen_by_the_query_and_a_refusal_changes_nothing() {
        let service = Service::over(MemoryEventStore::new()).await;

        let received = service
            .post("/stock/teapot/received", r#"{"quantity": 5}"#)
            .await;
        let other = service
            .post("/stock/kettle/received", r#"{"quantity": 40}"#)
            .await;
        let sold = service
            .post("/stock/teapot/sold", r#"{"quantity": 3}"#)
            .await;
        let refused = service
            .post("/stock/teapot/sold", r#"{"quantity": 3}"#)
            .await;
        let left = service.get("/stock/teapot").await;

        assert_eq!((received.0, other.0, sold.0), (201, 201, 201));
        assert_eq!(refused, (409, "2 on hand, 3 wanted".to_owned()));
        assert_eq!(left, (200, r#"{"on_hand":2}"#.to_owned()));
    }

    /// Rejects a handler that lets a bad request reach the store: a product
    /// code with a line break in it, a quantity of nothing, and one that is not
    /// a number.
    #[tokio::test]
    async fn a_request_that_makes_no_sense_is_the_callers_mistake() {
        let service = Service::over(MemoryEventStore::new()).await;

        let bad_code = service.get("/stock/tea%0Apot").await;
        let nothing = service
            .post("/stock/teapot/received", r#"{"quantity": 0}"#)
            .await;
        let words = service
            .post("/stock/teapot/received", r#"{"quantity": "five"}"#)
            .await;
        let left = service.get("/stock/teapot").await;

        assert_eq!((bad_code.0, nothing.0, words.0), (400, 422, 422));
        assert_eq!(left, (200, r#"{"on_hand":0}"#.to_owned()));
    }

    /// Eight requests for the last teapot at once: one is sold.
    ///
    /// The others are refused, or told to try again if five attempts were not
    /// enough for them. Rejects a handler that decides on what it read and
    /// appends without the condition, which can sell it more than once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_last_one_is_sold_once() {
        let service = Service::over(MemoryEventStore::new()).await;
        let received = service
            .post("/stock/teapot/received", r#"{"quantity": 1}"#)
            .await;
        assert_eq!(received.0, 201);

        let mut buyers = JoinSet::new();
        for _ in 0..8 {
            let address = service.address;
            buyers.spawn(async move {
                post(address, "/stock/teapot/sold", r#"{"quantity": 1}"#)
                    .await
                    .0
            });
        }
        let answers = buyers.join_all().await;

        let sold = answers.iter().filter(|status| **status == 201).count();
        assert_eq!(sold, 1, "{answers:?}");
        assert!(
            answers
                .iter()
                .all(|status| matches!(status, 201 | 409 | 503)),
            "{answers:?}"
        );
    }

    /// Rejects a `500` that repeats what the store said, which may name a host
    /// or a table.
    #[tokio::test]
    async fn a_store_that_fails_is_not_described_to_the_caller() {
        let service = Service::over(Broken).await;

        let asked = service.get("/stock/teapot").await;
        let told = service
            .post("/stock/teapot/sold", r#"{"quantity": 1}"#)
            .await;

        let answer = (500, "something went wrong here".to_owned());
        assert_eq!(asked, answer);
        assert_eq!(told, answer);
    }

    /// Rejects a mapping that calls a busy product a failure of the service:
    /// the caller should try again, and nothing was written.
    #[tokio::test]
    async fn a_product_that_stays_busy_is_worth_asking_about_again() {
        let service = Service::over(AlwaysBusy(MemoryEventStore::new())).await;

        let told = service
            .post("/stock/teapot/received", r#"{"quantity": 1}"#)
            .await;

        assert_eq!(told, (503, "this product is busy, try again".to_owned()));
    }

    #[derive(Debug, thiserror::Error)]
    #[error("could not reach db-7.internal")]
    struct Unreachable;

    /// A store that is down.
    struct Broken;

    impl SendEventStore for Broken {
        type Error = Unreachable;

        fn read(
            &self,
            _: &Query,
            _: ReadOptions,
        ) -> impl Stream<Item = Result<SequencedEvent, Unreachable>> + Send {
            Fails
        }

        async fn append(
            &self,
            _: &[Event],
            _: Option<&AppendCondition>,
        ) -> Result<SequencePosition, AppendError<Unreachable>> {
            Err(AppendError::Store(Unreachable))
        }

        async fn head(&self) -> Result<Option<SequencePosition>, Unreachable> {
            Err(Unreachable)
        }

        async fn contains_event_id(&self, _: EventId) -> Result<bool, Unreachable> {
            Err(Unreachable)
        }
    }

    /// A read that fails at once.
    struct Fails;

    impl Stream for Fails {
        type Item = Result<SequencedEvent, Unreachable>;

        fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Poll::Ready(Some(Err(Unreachable)))
        }
    }

    /// A store that answers reads and is never free to write.
    struct AlwaysBusy(MemoryEventStore);

    impl SendEventStore for AlwaysBusy {
        type Error = <MemoryEventStore as SendEventStore>::Error;

        fn read(
            &self,
            query: &Query,
            options: ReadOptions,
        ) -> impl Stream<Item = Result<SequencedEvent, Self::Error>> + Send {
            SendEventStore::read(&self.0, query, options)
        }

        async fn append(
            &self,
            _: &[Event],
            _: Option<&AppendCondition>,
        ) -> Result<SequencePosition, AppendError<Self::Error>> {
            // Another writer got there first, every time.
            Err(ConditionViolated::unspecified().into())
        }

        async fn head(&self) -> Result<Option<SequencePosition>, Self::Error> {
            SendEventStore::head(&self.0).await
        }

        async fn contains_event_id(&self, id: EventId) -> Result<bool, Self::Error> {
            SendEventStore::contains_event_id(&self.0, id).await
        }
    }
}
