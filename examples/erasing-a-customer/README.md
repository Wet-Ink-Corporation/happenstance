# erasing-a-customer

A customer asks to be forgotten, and their name is in a log nobody can edit.

Each customer's details are encrypted under a key of their own, so destroying the
key erases them from every copy of the log. Their orders still count, a view
rebuilt from the first event agrees with the live one, and so does a view built
from a backup made before they asked. A key that is lost, rather than destroyed,
stops the view instead of blanking the customer.

The guide page is [Erase one person's data](../../docs/erase-personal-data.md).

```console
cargo run -p erasing-a-customer
```

It uses SQLite files in your temporary directory and deletes them when it ends.
The keys are kept in memory, which is enough to show the idea and not enough to
copy: keep yours in a key management service.
