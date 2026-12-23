## Context

The Python backend is about 24k lines: 145 HTTP and WebSocket route handlers, an
MCP server, a queue worker, three in-process schedulers and 21 SQL migrations.
Its suite has 1,033 tests. Most call Python use cases over in-memory fakes, so
they cannot simply be pointed at another process.

## Goals / Non-Goals

**Goals:** identical external behaviour, lower memory and latency, the same
hexagonal boundaries, every test accounted for.

**Non-Goals:** new features, schema changes, frontend changes, fixing behaviour
clients may rely on. Bugs found are recorded and handled separately.

## Decisions

1. **Cargo workspace, crates as layers.** `domain <- application <- adapters`,
   following rustdrive. Cargo prevents imports that are not declared; a script in
   CI checks the declared direction, replacing import-linter.
2. **One binary, four roles.** One image, shared code pages and one composition
   root, instead of three interpreters.
3. **axum, tokio, sqlx, yrs, rmcp.** The first three are already used by our Rust
   services. `yrs` is the library underneath `pycrdt`, so the CRDT encoding is the
   same. SQL is checked at run time, so builds need no database.
4. **Port tests by module, tracked by name.** A manifest maps each Python test to
   its Rust counterpart, and CI fails on an unmapped test. This makes "no test
   dropped" checkable.
5. **Differential tests where Python semantics leak.** Formulas, rollups, number
   and date formatting, and `str()` of values depend on Python behaviour. Vectors
   generated from the Python code are replayed against the Rust code.
6. **Black-box parity run.** The same HTTP, WebSocket and MCP requests go to both
   backends and the normalized responses are compared.
7. **Python stays until cut-over.** Nothing is deleted while it is still needed as
   the reference, and rollback remains possible.

## Risks / Trade-offs

- *Formula language is parsed with Python's `ast`.* A hand-written parser must
  accept and reject the same input → large generated corpus, including rejects.
- *Fernet and VAPID formats* → decrypt fixtures written by Python, and the reverse.
- *PDF, DOCX and XLSX extraction uses different libraries* → text may differ in
  whitespace. Compared on generated and real files: Office and CSV output is
  identical, and PDF words agree with `pdftotext` at least as well as `pypdf` did.
- *Validation errors (422) have a FastAPI-specific body* → reproduce the
  `detail` list the web client reads, and compare it in the parity run.

## Deliberate Differences

Found by comparing the two backends. None changes stored data or a response the
web client depends on.

*Stricter or safer*
- Unreadable zip, PDF and Excel files answer with a validation error, not a 500.
- Files are parsed on a separate thread pool, so they no longer block requests.
- PDF streams above 256 MiB expanded, sheets above 5 million cells, and PDF forms
  or page trees nested without end are refused or read without their layout.
- Blocks of a snapshot that are not a list, `nan` or `inf` in number cells, and
  unknown status values in the RAG webhook are validation errors. A sheet column
  with `nan` or `inf` is imported as text.
- Bus subscribers that fall 1,024 messages behind are disconnected.
- Saving the shared custom instructions of a workspace a second time works. Python
  answered with an error, because its upsert never matched the row.
- Replicas that start together take turns to migrate the database.
- A failed model call during link inference is retried and not cached.
- CRDT updates that arrive before their dependencies are kept, not dropped.
- Ids and file names are encoded in the URLs of other services. Deleting a file
  with `?`, `#` or `/` in its name from the knowledge base works.
- Drive searches with a quote in them work.
- Connections and redirects of the MCP client may not lead to internal addresses,
  not just the endpoint itself.
- An invalid base URL of a service or an invalid VAPID key stops the start. Python
  failed on every use.
- An invalid state vector and CRDT updates that cannot be read are refused. Python
  answered with a 500, or stored them.
- The relay subscribes before it reads the document, so no update is lost in
  between. It disconnects clients that stopped answering or fall behind.
- All roles read the same settings. The MCP server had no Redis or blob settings,
  so its edits did not reach open editors.
- MCP tools report unexpected failures as "internal error", without details of the
  database.

*Requests*
- A 422 lists the first problem only, and its wording differs. Its place in the
  request (`loc`) is the same.
- Negative limits are validation errors. `%2F` in file names works.
- The checks of e-mail addresses are simpler.
- The `Allow` header of a 405 lists all methods.
- `/docs` and `/redoc` are gone. `/openapi.json` stays, as a file in the repository.

*Text of messages*
- A missing tool argument reads "`name` required", null counts as missing, and an
  unknown tool of any family reads "unknown tool 'name'".
- The wording of formula syntax errors differs.

*Formats*
- PDF text has a paragraph for each paragraph, where Python had one for each page.
- Sheets are as wide as their last used column, whatever width the file declares.
- Whole floats in JSON may be written `1` or `1.0`.

*Formula corner cases*
- Integers beyond 128 bits become floats. Bytes, complex and ellipsis literals
  give a blank result, and `\N{...}` escapes are rejected. `%` formatting takes
  one value and `%s %d %i %f %%`.

*Operation*
- `CYBERARCHE_API_HOST` and `CYBERARCHE_API_PORT` replace options of uvicorn.
  `CYBERARCHE_MCP_FORWARDED_ALLOW_IPS` has no use, because the redirect of `/mcp/`
  is relative.
- `cyberarche health URL` replaces Python in the health checks of the containers.

## Migration Plan

1. Build and test the Rust backend beside the Python one.
2. Pass the test manifest, the parity run and the benchmark.
3. Switch the image and compose commands. Schema is unchanged, so rollback is
   redeploying the previous image.
4. Remove the Python backend and the comparison tools in a separate commit. The
   recorded reference vectors stay as fixtures of the Rust tests.
