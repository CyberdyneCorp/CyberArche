# Performance

The backend moved from Python to Rust to use less memory and answer faster. Both
were measured on the same machine (24 cores), against the same PostgreSQL and
Redis, with one API process each and 16 connections that send requests without a
pause. They took turns, and the best of three rounds counts, because the machine
was also running other work.

| Memory | Python | Rust |
|---|---|---|
| Idle `api` | 98.0 MB | 8.5 MB |
| Idle `mcp` | 91.8 MB | 7.2 MB |
| Idle `workers` | 83.8 MB | 6.1 MB |
| `api` after the load | 112.7 MB | 47.3 MB |

| Throughput | Python | Rust |
|---|---|---|
| List workspaces | 1067/s | 31678/s |
| Read 300 blocks | 170/s | 4341/s |
| 200 rows with a formula | 161/s | 2988/s |
| Rename a document | 803/s | 11939/s |

| Latency, p50 / p95 | Python | Rust |
|---|---|---|
| List workspaces | 11.25 / 14.12 ms | 0.49 / 0.67 ms |
| Read 300 blocks | 86.98 / 122.6 ms | 3.67 / 4.32 ms |
| 200 rows with a formula | 101.82 / 115.52 ms | 4.09 / 4.89 ms |
| Rename a document | 19.1 / 21.95 ms | 1.33 / 1.57 ms |

| CPU per request | Python | Rust |
|---|---|---|
| List workspaces | 0.76 ms | 0.22 ms |
| Read 300 blocks | 5.59 ms | 1.55 ms |
| 200 rows with a formula | 6.46 ms | 1.71 ms |
| Rename a document | 1.26 ms | 0.35 ms |

Reading the numbers:

- Memory is what a process holds itself, plus its share of pages it has in common
  with others (PSS).
- A Python process uses one core, the Rust process all of them. That explains why
  throughput grows more than CPU time per request shrinks. On one core, expect a
  factor of about 3.5.
- Latency is under full load, so it includes waiting for the other connections.

To repeat it, with `TEST_DATABASE_URL` and `TEST_REDIS_URL` set as described in
`integration-testing.md`:

```bash
cargo build --release -p cyberarche-server --bin cyberarche --example load
uv run python scripts/parity/benchmark.py
```

After changing the tables, redraw the charts in the README:
`python3 scripts/performance_chart.py`.
