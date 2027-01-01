# rebuilding-read-models

A warehouse log with four read models over it, and what an operator does to them:
run them at different speeds, add one late, replace one that counted wrongly,
reset and rebuild one, and keep going when one is broken.

It shows that each view has its own checkpoint, that a replacement is built
beside the view it replaces and swapped in one transaction, and that a failing
view stops only itself.

```console
cargo run -p rebuilding-read-models
```

It prints the path of the SQLite file it writes, in your temporary directory.
The how-to is [Rebuild a read model](../../docs/rebuild-a-read-model.md).
