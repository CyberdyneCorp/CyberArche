//! Sends the same request over and over, for `scripts/parity/benchmark.py`:
//! `load URL TOKEN CONNECTIONS SECONDS [METHOD BODY]`. Prints JSON.

use anyhow::Context;
use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, Method, RequestBuilder};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

async fn repeat(request: RequestBuilder, until: Instant) -> anyhow::Result<Vec<Duration>> {
    let mut times = Vec::new();
    while Instant::now() < until {
        let request = request.try_clone().context("the body is in memory")?;
        let started = Instant::now();
        request.send().await?.error_for_status()?.bytes().await?;
        times.push(started.elapsed());
    }
    Ok(times)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [url, token, connections, seconds, rest @ ..] = arguments.as_slice() else {
        anyhow::bail!("usage: load URL TOKEN CONNECTIONS SECONDS [METHOD BODY]");
    };
    let mut request = Client::new().get(url);
    if let [method, body] = rest {
        let method: Method = method.parse()?;
        request = Client::new().request(method, url).body(body.clone());
        request = request.header(CONTENT_TYPE, "application/json");
    }
    let request = request.bearer_auth(token);
    let seconds: u64 = seconds.parse()?;
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut tasks = JoinSet::new();
    for _ in 0..connections.parse()? {
        let request = request.try_clone().context("the body is in memory")?;
        tasks.spawn(repeat(request, until));
    }
    let mut times = Vec::new();
    while let Some(done) = tasks.join_next().await {
        times.extend(done??);
    }
    times.sort_unstable();
    let percentile = |percent: usize| {
        let time = times[(times.len() - 1) * percent / 100];
        (time.as_secs_f64() * 1e5).round() / 100.0
    };
    let result = serde_json::json!({
        "per_second": times.len() as u64 / seconds,
        "p50_ms": percentile(50),
        "p95_ms": percentile(95),
        "p99_ms": percentile(99),
    });
    println!("{result}");
    Ok(())
}
