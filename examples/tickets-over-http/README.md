# tickets-over-http

Seats are sold over HTTP by one process, while a second process keeps the read
model. Both use one SQLite file.

It shows clients racing for a seat over real sockets and exactly one winning,
and how a reader sees their own write: a read of the view answers `202` until
the view has reached the position the write returned.

```console
cargo run -p tickets-over-http
```

With no argument it starts both processes itself, runs the story and stops them.
To run them yourself, pass `serve` or `project` and a database path.
The HTTP code is hand-written and small, so that no web framework stands between
you and the library. It isn't a server to deploy.
