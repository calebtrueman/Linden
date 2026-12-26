//! Fetching small documents over HTTPS.
use crate::{Error, Result};
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;

const LIMIT: usize = 8 << 20;
const MISSING: &str = "HTTP 404";

fn agent() -> &'static Agent {
    static A: OnceLock<Agent> = OnceLock::new();
    A.get_or_init(|| {
        // Trust what the system trusts, a certificate of the company included.
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        Agent::config_builder()
            .https_only(true)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(Duration::from_secs(10)))
            .timeout_recv_body(Some(Duration::from_secs(300)))
            .user_agent(concat!("Smooth/", env!("CARGO_PKG_VERSION")))
            .tls_config(tls)
            .build()
            .into()
    })
}

pub fn get(url: &str) -> Result<String> {
    fetch(url, LIMIT, |_| {}).map(|b| String::from_utf8_lossy(&b).into_owned())
}
/// The server has answered that there is no such thing.
pub fn missing(e: &Error) -> bool {
    e.message() == MISSING
}

/// Not more than about `limit` bytes. `so_far` hears how many there are.
pub fn fetch(url: &str, limit: usize, mut so_far: impl FnMut(usize)) -> Result<Vec<u8>> {
    let mut r = agent().get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => Error::new(MISSING),
        ureq::Error::StatusCode(n) => Error::new(format!("HTTP {n}")),
        e => Error::new(e.to_string()),
    })?;
    if r.status().as_u16() != 200 {
        return Err(Error::new(format!("HTTP {}", r.status().as_u16())));
    }
    let mut from = r.body_mut().as_reader();
    let mut out = vec![];
    let mut b = [0u8; 16384];
    loop {
        let n = from.read(&mut b).map_err(|e| Error::new(e.to_string()))?;
        if n == 0 || out.len() > limit {
            return Ok(out);
        }
        out.extend_from_slice(&b[..n]);
        so_far(out.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_https_is_fetched() {
        assert!(fetch("http://example.com/a", 10, |_| {}).is_err());
        assert!(fetch("", 10, |_| {}).is_err());
    }
}
