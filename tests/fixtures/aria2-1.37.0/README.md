# Diagnostic provenance

These complete diagnostic records are derived from aria2 1.37.0, pinned by
`runtime-manifest.json` to `02f2d0d8472b3c38c29b4dba8c75ebd5fdd2899a`.
They preserve the ERROR header, exception source, numeric error code, and nested
exception structure; timestamp, CUID, public URI and OS cause are deterministic.
They are source-derived fixtures, not captures from executing a runtime binary.

- `Exception.cc:97–121`: `Exception::stackTrace()` emits the exception header and
  optional nested `->` records. Constructors at lines 40–46 and 78–84 default to
  `UNKNOWN_ERROR=1`.
- `AbstractCommand.cc:347–356`: abort exceptions wrap the original exception with
  a URI record; `:374–380` logs the final retry exception directly.
- `AbstractCommand.cc:311–312`, `:856`: network and connection failures use
  `DL_RETRY_EX`, with text from `message.h:172–174`.
- `SocketCore.cc:1019`: TLS handshake failures use `DL_ABORT_EX`.
- `HttpConnection.cc:156`: premature response EOF uses `DL_RETRY_EX` and
  `message.h:235`.

Source: https://github.com/aria2/aria2/tree/02f2d0d8472b3c38c29b4dba8c75ebd5fdd2899a/src
