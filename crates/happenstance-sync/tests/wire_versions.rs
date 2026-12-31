//! WF-13: every format version in the range this build states is one it reads,
//! and one it answers in.
//!
//! The bytes here are written down, not computed. A test that encodes with this
//! build and decodes with this build passes whatever the format does, which is
//! no evidence about a peer that was built last year.
//!
//! # When you raise `FORMAT_VERSION`
//!
//! The tests walk `OLDEST_FORMAT_VERSION..=FORMAT_VERSION`, so the new number
//! has no recorded bytes and they fail. Add a `Recorded` for it and leave the
//! old ones alone: they are what a deployed peer still sends. If an old one then
//! fails to decode, the build has to learn to read it, not the recording to
//! change. Dropping a version means raising `OLDEST_FORMAT_VERSION`, which is a
//! major release from `1.0.0`.

/// `cfg(test)` so that the helpers count as test code to clippy, as the tests
/// themselves do. The name is the prefix `spec/SPECIFICATION.md` cites.
#[cfg(test)]
mod wire {
    use core::fmt::Debug;

    use core::cell::Cell;

    use happenstance_core::{
        AppendCondition, Event, EventId, EventType, MemoryStoreError, Query, QueryItem, RecordedAt,
        SequencePosition, StoreId, Tag, Tags,
    };
    use happenstance_sync::runner::{Edge, EdgeState, Failure, Phase, StepError};
    use happenstance_sync::wire::{
        Envelope, FORMAT_VERSION, OLDEST_FORMAT_VERSION, PullRequest, ResumeToken, Route,
        check_format_version,
    };
    use happenstance_sync::write_group::GroupOrderError;
    use happenstance_sync::{
        Ack, Classify, EventGroup, Exchange, FailureClass, MemoryIngestStore, Pulled, PushBatch,
        RemoteSyncPeer, ReplicatedEvent, ServeError, StoreSyncPeer, SyncPeer, Waiting, Watermark,
        serve_sync,
    };
    use serde::Serialize;
    use serde::de::DeserializeOwned;

    /// One message as some build wrote it, in both formats.
    struct Bytes {
        /// Postcard, in hex.
        postcard: &'static str,
        json: &'static str,
    }

    /// The four messages as a build at `version` wrote them.
    struct Recorded {
        version: u16,
        pull: Bytes,
        push: Bytes,
        pulled: Bytes,
        ack: Bytes,
    }

    /// Every version this build promises to read. Append; do not edit.
    ///
    /// Version 3 was recorded from the published `happenstance-sync` 0.8.0.
    const RECORDED: &[Recorded] = &[Recorded {
        version: 3,
        pull: Bytes {
            postcard: "03010132",
            json: r#"{"format_version":3,"message":{"from":"2"}}"#,
        },
        push: Bytes {
            postcard: "030101010101010b53656174436c61696d65640107736561743a733100015e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e0180c0e285e3680b53656174436c61696d656404deadbeef0107736561743a7331010101",
            json: r#"{"format_version":3,"message":{"groups":[{"guard":{"guards":[{"query":{"Items":[{"types":["SeatClaimed"],"tags":["seat:s1"]}]},"after":null}]},"events":[{"id":{"store":"5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e","position":1},"recorded_at":1800000000000,"event":{"event_type":"SeatClaimed","data":"3q2+7w==","tags":["seat:s1"],"metadata":"AQ=="}}]}]}}"#,
        },
        pulled: Bytes {
            postcard: "030101010101010b53656174436c61696d65640107736561743a733100015e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e0180c0e285e3680b53656174436c61696d656404deadbeef0107736561743a733101010101320204010a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a",
            json: r#"{"format_version":3,"message":{"batch":{"groups":[{"guard":{"guards":[{"query":{"Items":[{"types":["SeatClaimed"],"tags":["seat:s1"]}]},"after":null}]},"events":[{"id":{"store":"5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e","position":1},"recorded_at":1800000000000,"event":{"event_type":"SeatClaimed","data":"3q2+7w==","tags":["seat:s1"],"metadata":"AQ=="}}]}]},"resume":"2","waiting":{"events":4},"responder":"0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a"}}"#,
        },
        ack: Bytes {
            postcard: "030201015e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e01010a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a",
            json: r#"{"format_version":3,"message":{"appended":2,"skipped":1,"confirmed":[["5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e",1]],"responder":"0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a"}}"#,
        },
    }];

    fn recorded(version: u16) -> &'static Recorded {
        RECORDED
            .iter()
            .find(|recorded| recorded.version == version)
            .unwrap_or_else(|| panic!("no recorded bytes for format version {version}"))
    }

    const ORIGIN: StoreId = StoreId::from_bytes([0x5E; 16]);
    const RESPONDER: StoreId = StoreId::from_bytes([0x0A; 16]);
    const SEAT_CLAIMED: EventType = EventType::from_static("SeatClaimed");

    fn seat() -> Tags {
        [Tag::from_static("seat:s1")].into_iter().collect()
    }

    fn pull() -> PullRequest {
        PullRequest::after(ResumeToken::new("2"))
    }

    /// One guarded group, with a payload, metadata and a tag.
    fn push() -> PushBatch {
        let guard = AppendCondition::new(Query::from_item(
            QueryItem::new([SEAT_CLAIMED], seat()).expect("a type and a tag constrain an item"),
        ));
        let event = Event::new(SEAT_CLAIMED, vec![0xde, 0xad, 0xbe, 0xef])
            .expect("four bytes is under every limit")
            .with_tags(seat())
            .with_metadata(vec![0x01]);
        PushBatch::new(vec![EventGroup::new(
            Some(guard),
            vec![ReplicatedEvent::new(
                EventId::new(ORIGIN, SequencePosition::FIRST),
                RecordedAt::from_millis(1_800_000_000_000),
                event,
            )],
        )])
    }

    fn pulled() -> Pulled<ResumeToken> {
        Pulled::new(push(), ResumeToken::new("2"))
            .with_waiting(Waiting::counted(4))
            .with_responder(RESPONDER)
    }

    fn ack() -> Ack {
        let mut confirmed = Watermark::new();
        confirmed.advance(ORIGIN, SequencePosition::FIRST);
        let mut ack = Ack::default().with_responder(RESPONDER);
        ack.appended = 2;
        ack.skipped = 1;
        ack.confirmed = confirmed;
        ack
    }

    fn unhex(hex: &str) -> Vec<u8> {
        hex.as_bytes()
            .chunks(2)
            .map(|pair| {
                let pair = core::str::from_utf8(pair).expect("hex is ASCII");
                u8::from_str_radix(pair, 16).expect("a recording is hex")
            })
            .collect()
    }

    fn reads<T: DeserializeOwned + PartialEq + Debug>(version: u16, bytes: &Bytes, means: &T) {
        let postcard: Envelope<T> =
            postcard::from_bytes(&unhex(bytes.postcard)).expect("a recorded message decodes");
        let json: Envelope<T> =
            serde_json::from_str(bytes.json).expect("a recorded message decodes");

        for envelope in [postcard, json] {
            assert_eq!(envelope.format_version(), version);
            assert_eq!(envelope.message(), means);
        }
    }

    fn writes<T: Serialize>(message: T, bytes: &Bytes) {
        let envelope = Envelope::new(message);
        let json = serde_json::to_string(&envelope).expect("a message encodes");
        let postcard = postcard::to_stdvec(&envelope).expect("a message encodes");

        assert_eq!(json, bytes.json);
        assert_eq!(postcard, unhex(bytes.postcard));
    }

    /// Bytes recorded at each version in the range still decode, to the message
    /// they were written from.
    ///
    /// **Wrong implementation it rejects:** the format bumped as versions 2 and
    /// 3 were, by changing a shape and moving `FORMAT_VERSION`, with the range
    /// left open below it. The old number is accepted, and the message behind it
    /// then fails as malformed or decodes as something else.
    #[test]
    fn every_version_in_the_range_is_read() {
        for version in OLDEST_FORMAT_VERSION..=FORMAT_VERSION {
            let recorded = recorded(version);

            reads(version, &recorded.pull, &pull());
            reads(version, &recorded.push, &push());
            reads(version, &recorded.pulled, &pulled());
            reads(version, &recorded.ack, &ack());
        }
    }

    /// The newest recording is what this build writes. Without it, the test
    /// above could be reading bytes no build ever sent.
    #[test]
    fn the_newest_recording_is_what_this_build_writes() {
        let newest = recorded(FORMAT_VERSION);

        writes(pull(), &newest.pull);
        writes(push(), &newest.push);
        writes(pulled(), &newest.pulled);
        writes(ack(), &newest.ack);
    }

    /// A version past either end is refused, with a class that says which side is
    /// behind: `Park` when it is this one, `Stop` when it is the sender.
    ///
    /// **Wrong implementation it rejects:** one class for both, which is what
    /// 0.8 did. A runner reads only the class, so an edge waiting for an upgrade
    /// was reported as one that is configured wrong.
    #[test]
    fn a_refused_version_says_which_side_is_behind() {
        for (found, class) in [
            (FORMAT_VERSION + 1, FailureClass::Park),
            (OLDEST_FORMAT_VERSION - 1, FailureClass::Stop),
        ] {
            let refused = check_format_version(found).expect_err("outside the range");
            assert_eq!(refused.class(), class, "{refused}");
        }
    }

    /// A request is answered in the version it was sent in.
    ///
    /// **Wrong implementation it rejects:** a server that reads an old request
    /// and answers in its own newest version. The old peer refuses the answer,
    /// so reading its request bought nothing.
    ///
    /// **It holds today only because the range is one version wide.** Nothing
    /// carries a request's version to its reply: `serve_sync` writes
    /// `FORMAT_VERSION`. This fails on the day the range widens, and that is its
    /// job until then.
    // Not `#[tokio::test]`: `cargo xtask spec-trace` finds the tests a clause
    // cites by a plain `#[test]` over a plain `fn`.
    #[test]
    fn a_request_is_answered_in_its_own_version() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime with no I/O builds");
        for version in OLDEST_FORMAT_VERSION..=FORMAT_VERSION {
            let store = || MemoryIngestStore::with_store_id(RESPONDER);
            let peer = StoreSyncPeer::new(store(), store());
            let recorded = recorded(version);

            for (route, request) in [(Route::Pull, &recorded.pull), (Route::Push, &recorded.push)] {
                let request = unhex(request.postcard);
                let reply = runtime
                    .block_on(serve_sync(&peer, route, &request))
                    .expect("a recorded request is served");

                let (answered, _) =
                    postcard::take_from_bytes::<u16>(&reply).expect("a reply leads with a version");
                assert_eq!(answered, version, "{route}");
            }
        }
    }

    /// A hub one version behind its device, until it is upgraded: a request
    /// reaches it under a number it does not read.
    #[derive(Debug)]
    struct HubBehind {
        hub: StoreSyncPeer<MemoryIngestStore, MemoryIngestStore>,
        upgraded: Cell<bool>,
        asked: Cell<usize>,
    }

    impl Exchange for &HubBehind {
        type Error = ServeError<GroupOrderError, MemoryStoreError>;

        async fn exchange(
            &self,
            route: Route,
            mut request: Vec<u8>,
        ) -> Result<Vec<u8>, Self::Error> {
            self.asked.set(self.asked.get() + 1);
            if !self.upgraded.get() {
                let (_, message) =
                    postcard::take_from_bytes::<u16>(&request).expect("a request has a version");
                let mut newer = postcard::to_stdvec(&(FORMAT_VERSION + 1)).expect("a u16 encodes");
                newer.extend_from_slice(message);
                request = newer;
            }
            serve_sync(&self.hub, route, &request).await
        }
    }

    /// A device ahead of its hub parks, asks nothing more, and stays parked when
    /// the hub is upgraded; an edge built again then syncs. This is the cost
    /// ADR-0125 states for `Park`, driven through the runner.
    ///
    /// **Wrong implementation it rejects:** a class that keeps the edge
    /// exchanging, or one that stops it as misconfigured.
    #[tokio::test]
    async fn a_device_ahead_of_its_hub_parks_until_its_edge_is_built_again() {
        let store = || MemoryIngestStore::with_store_id(RESPONDER);
        let link = HubBehind {
            hub: StoreSyncPeer::new(store(), store()),
            upgraded: Cell::new(false),
            asked: Cell::new(0),
        };
        let peer = RemoteSyncPeer::new(&link, link.hub.limits());
        let device = MemoryIngestStore::with_store_id(ORIGIN);
        let mut edge = Edge::new();

        let refused = edge.step(&peer, &device).await;

        assert!(matches!(refused, Err(StepError::Pull(_))), "{refused:?}");
        let cause = Failure::new(Phase::Pull, FailureClass::Park);
        assert_eq!(edge.status().state, EdgeState::Parked(cause));
        let asked = link.asked.get();
        link.upgraded.set(true);
        let still = edge.step(&peer, &device).await;
        assert!(matches!(still, Err(StepError::Parked(_))), "{still:?}");
        assert_eq!(link.asked.get(), asked, "a parked edge asks nothing");

        Edge::new()
            .step(&peer, &device)
            .await
            .expect("an edge built after the upgrade exchanges");
    }
}
