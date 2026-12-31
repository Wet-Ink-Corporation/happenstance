# transfers-on-sqlite

Money moves between two accounts, on a SQLite file. Halfway through, the program
drops every handle, reopens the file and carries on.

It shows `commit` and `run_projection` against `happenstance-sqlite`, a
read-model table in the same file as the log, and a checkpoint that survives the
reopen: running the projection again applies nothing.

```console
cargo run -p transfers-on-sqlite
```

It prints the path of the database it writes, in your temporary directory. It
runs in one process and never crashes, so it proves nothing about power loss.

Next: [`rebuilding-read-models`](../rebuilding-read-models) runs several views.
