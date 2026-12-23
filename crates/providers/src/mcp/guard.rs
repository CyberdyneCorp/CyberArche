//! Keeps requests to MCP servers out of internal networks. Users choose the
//! endpoint of a connector, and could otherwise reach cloud metadata or
//! internal services through this server, or scan for them (audit F-002).

use anyhow::Context;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::redirect::{Attempt, Policy};
use reqwest::{ClientBuilder, Url};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use thiserror::Error;

const MAX_REDIRECTS: usize = 10;

#[derive(Debug, Error)]
#[error("{0}")]
pub struct EndpointNotAllowed(String);

/// Fails with [`EndpointNotAllowed`] unless the endpoint is an HTTP URL whose
/// host has public addresses only.
pub async fn check_endpoint(endpoint: &str, allow_private_networks: bool) -> anyhow::Result<()> {
    let refuse = |message: String| EndpointNotAllowed(message);
    let url = Url::parse(endpoint).map_err(|error| refuse(format!("invalid endpoint: {error}")))?;
    check_scheme(&url)?;
    let host = url.host_str().filter(|host| !host.is_empty());
    let host = host.ok_or_else(|| refuse("endpoint has no host".to_owned()))?;
    if allow_private_networks {
        return Ok(());
    }
    match literal_address(&url) {
        Some(address) => check_addresses(host, &[address])?,
        None => {
            resolve_public(host).await?;
        }
    }
    Ok(())
}

/// Applies the same rules to every connection and redirect of a client. A name
/// can resolve to another address than it did when the endpoint was checked.
pub(super) fn protect(client: ClientBuilder, allow_private_networks: bool) -> ClientBuilder {
    if allow_private_networks {
        return client.redirect(Policy::limited(MAX_REDIRECTS));
    }
    client
        .dns_resolver(PublicAddresses)
        .redirect(Policy::custom(follow_public))
}

struct PublicAddresses;

impl Resolve for PublicAddresses {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addresses = resolve_public(name.as_str()).await?;
            let addresses = addresses
                .into_iter()
                .map(|address| SocketAddr::new(address, 0));
            Ok(Box::new(addresses) as Addrs)
        })
    }
}

/// Addresses in a URL do not go through the resolver.
fn follow_public(attempt: Attempt<'_>) -> reqwest::redirect::Action {
    if attempt.previous().len() > MAX_REDIRECTS {
        return attempt.error(EndpointNotAllowed("too many redirects".to_owned()));
    }
    let url = attempt.url();
    let address = literal_address(url).map_or(Ok(()), |address| {
        check_addresses(url.host_str().unwrap_or_default(), &[address])
    });
    match check_scheme(url).and(address) {
        Ok(()) => attempt.follow(),
        Err(error) => attempt.error(error),
    }
}

fn check_scheme(url: &Url) -> Result<(), EndpointNotAllowed> {
    match url.scheme() {
        "http" | "https" => Ok(()),
        scheme => {
            let message = format!("endpoint scheme '{scheme}' is not allowed (use https)");
            Err(EndpointNotAllowed(message))
        }
    }
}

fn literal_address(url: &Url) -> Option<IpAddr> {
    let host = url.host_str()?;
    host.trim_matches(['[', ']']).parse().ok()
}

async fn resolve_public(host: &str) -> anyhow::Result<Vec<IpAddr>> {
    let resolved = tokio::net::lookup_host((host, 0)).await;
    let unresolved = || EndpointNotAllowed(format!("endpoint host '{host}' did not resolve"));
    let addresses: Vec<_> = resolved.with_context(unresolved)?.map(|a| a.ip()).collect();
    check_addresses(host, &addresses)?;
    Ok(addresses)
}

fn check_addresses(host: &str, addresses: &[IpAddr]) -> Result<(), EndpointNotAllowed> {
    if !addresses.is_empty() && addresses.iter().all(is_public) {
        return Ok(());
    }
    let message = format!("endpoint host '{host}' resolves to a non-public address");
    Err(EndpointNotAllowed(message))
}

fn is_public(address: &IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(*address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

/// See the IANA registry of special-purpose addresses.
fn is_public_v4(address: Ipv4Addr) -> bool {
    let is_special = matches!(
        address.octets(),
        [0 | 240.., ..] | [192, 0, 0, _] | [198, 18 | 19, ..]
    );
    let is_internal = address.is_private() || address.is_loopback() || address.is_link_local();
    !(is_special || is_internal || address.is_multicast() || address.is_documentation())
}

/// Global unicast addresses, except those that are special or stand for an
/// IPv4 address (6to4 and Teredo).
fn is_public_v6(address: &Ipv6Addr) -> bool {
    match address.segments() {
        [0x2001, second, ..] => second >= 0x0200 && second != 0x0db8,
        [0x2002, ..] | [0x3fff, 0..=0x0fff, ..] => false,
        [first, ..] => (0x2000..0x4000).contains(&first),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use axum::Router;
    use axum::response::Redirect;
    use axum::routing::get;
    use tokio::net::TcpListener;

    /// Redirects two paths to itself and answers "inside" on the others.
    async fn internal_server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let own_url = url.clone();
        let by_address = get(move || async move { Redirect::temporary(&own_url) });
        let port = listener.local_addr().unwrap().port();
        let by_name = format!("http://localhost:{port}/");
        let by_name = get(move || async move { Redirect::temporary(&by_name) });
        let app = Router::new()
            .route("/to-address", by_address)
            .route("/to-name", by_name)
            .fallback(|| async { "inside" });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    /// The first URL is not checked here, so it stands for a public server.
    #[tokio::test]
    async fn redirects_into_internal_networks_are_refused() {
        let server = internal_server().await;
        let guarded = protect(ClientBuilder::new(), false).build().unwrap();
        let open = protect(ClientBuilder::new(), true).build().unwrap();
        for path in ["to-address", "to-name"] {
            let url = format!("{server}/{path}");
            let error = guarded.get(&url).send().await.unwrap_err();
            assert!(format!("{:#}", anyhow::Error::from(error)).contains("non-public"));
            let answer = open.get(&url).send().await.unwrap();
            assert_eq!(answer.text().await.unwrap(), "inside");
        }
    }

    #[tokio::test]
    async fn names_are_checked_again_when_connecting() {
        let server = internal_server().await.replace("127.0.0.1", "localhost");
        let guarded = protect(ClientBuilder::new(), false).build().unwrap();
        assert!(guarded.get(server).send().await.is_err());
    }
}
