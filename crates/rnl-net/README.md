# rnl-net

Native hosts choose a `NetworkPolicy` before calling `Fetcher`. The default rejects all
requests before DNS. `NetworkPolicy::offline()` reports a distinct offline result.
There is no interactive permission callback. A host requiring consent must obtain it
before enabling requests. Redirects are off by default. When enabled they are limited
to five hops, repeat the address checks, discard a custom Accept value on origin
changes and cannot downgrade HTTPS. Each connection uses a verified socket address
and TLS verifies the original host name for that hop. Trust roots are initialized
once per process from webpki-roots and optional PEM certificates in `SSL_CERT_FILE`.

A fetcher and its clones share six request slots by default. The default file limit is
32 MiB for both wire and decoded bodies. The only supported content encodings are
identity and gzip. The in-flight limit (128 MiB) counts retained wire and expanded
body bytes while downloading or decoding. Headers and transport buffers are separate.
The cumulative limit (also 128 MiB) counts completed decoded responses, including
bodies that fail a subsequent integrity check. Dropping a response does not refund it.

`fetch_until` accepts an absolute deadline. Queueing, DNS, redirects and body reads
share the deadline. `fetch_many` shares one deadline across the batch and returns
results in input order. `cancel()` ends the session for all clones. A blocking OS
operation may take longer to unwind, keeping its slot until the worker exits.
