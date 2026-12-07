//! Tests for the shared, hardened outbound-HTTP-client infrastructure
//! (Task 5.0 of the issue-tracker abstraction, ADR-007 / issue-tracker.md
//! §6; threat-model "Tracker Connection Configuration and Outbound Request
//! Risk" — **High** severity).
//!
//! # Test-double strategy
//!
//! `wiremock` is already a dev-dependency elsewhere in this workspace
//! (`crates/developer_platforms`, `=0.6.5`), but this file deliberately does
//! **not** add it here. Two of the hardest, highest-value scenarios below
//! need byte-level control a declarative mock-HTTP-server library cannot
//! express:
//!
//! - **Proving the response-size cap is enforced while streaming, not after
//!   full buffering** requires a server that writes data forever and never
//!   closes the connection — wiremock serves a fixed, pre-built body and has
//!   no notion of an unbounded/never-completing response.
//! - **Proving DNS-rebinding safety** requires controlling what a hostname
//!   resolves to, independently of wiremock's bound socket address — this
//!   needs a hand-rolled `reqwest::dns::Resolve` double regardless of which
//!   HTTP-mocking approach is used for the socket side.
//!
//! Given that, every test below (including the simple round-trip/redirect/
//! timeout cases, for consistency within this one file) uses a minimal
//! `tokio::net::TcpListener`-based raw-socket double instead, built on
//! `tokio` (already a dependency), adding no new dependency to this crate.
//!
//! # Tier map
//!
//! - **Tier 1** (specification / happy path): client construction succeeds
//!   for valid profiles, a basic request/response round trip, `CappedResponse`
//!   field-sensitivity, `revalidate_redirect_target`'s happy path.
//! - **Tier 2** (adversarial): every individual blocked-range boundary
//!   (first/last-inside, just-outside, both sides) for all eight ranges
//!   named in issue-tracker.md §6 point 3, plus two IPv4-mapped-IPv6 bypass
//!   checks flagged as a recommended addition beyond the literal range list
//!   (see the dedicated comment there); `HardenedResolver` filtering
//!   semantics including a genuine DNS-rebinding scenario (a fake resolver
//!   returning a *different* address on a later call for the same name);
//!   resolver-wiring-into-the-client proof; redirect-never-followed;
//!   timeout boundary (under/over); response-cap boundary (at/over) and the
//!   during-streaming proof; https-only enforcement at the client layer;
//!   `revalidate_redirect_target` rejection paths.
//! - **Tier 3** (property-based): every blocked CIDR range sampled across
//!   its *entire* space (not just boundary literals), a curated
//!   known-public sampling proven never blocked, a totality/no-panic
//!   property, and a generative cross-check tying `is_blocked_address`'s
//!   verdict to `HardenedResolver`'s behaviour so the two cannot silently
//!   drift apart.

use super::*;
use std::{
    future::Future,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use proptest::prelude::*;
use reqwest::dns::Resolve as _;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

// ---------------------------------------------------------------------------
// Shared test infrastructure
// ---------------------------------------------------------------------------

/// Builds an `IpAddr::V4` from four octets — shorthand used throughout the
/// `is_blocked_address` boundary and property tests below.
fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(a, b, c, d))
}

/// Builds an `IpAddr::V6` from eight 16-bit segments — shorthand used
/// throughout the `is_blocked_address` boundary and property tests below.
fn v6(segments: [u16; 8]) -> IpAddr {
    IpAddr::V6(Ipv6Addr::new(
        segments[0],
        segments[1],
        segments[2],
        segments[3],
        segments[4],
        segments[5],
        segments[6],
        segments[7],
    ))
}

/// Asserts `is_blocked_address(addr)` is `true`, with a message naming the
/// offending address on failure.
fn assert_blocked(addr: IpAddr) {
    assert!(is_blocked_address(addr), "expected {addr} to be blocked");
}

/// Asserts `is_blocked_address(addr)` is `false`, with a message naming the
/// offending address on failure.
fn assert_allowed(addr: IpAddr) {
    assert!(
        !is_blocked_address(addr),
        "expected {addr} to be allowed (not blocked)"
    );
}

/// Runs `fut` under an external `bound`, panicking with a diagnostic message
/// if it is not reached — used so a test whose whole point is "this must
/// fail fast" cannot instead hang the test suite indefinitely if the
/// implementation under test is (or remains, pre-GREEN) broken in the
/// direction of never returning at all.
async fn with_test_bound<F: Future>(fut: F, bound: Duration) -> F::Output {
    tokio::time::timeout(bound, fut)
        .await
        .expect("operation exceeded its test-level time bound — it hung instead of failing fast")
}

/// Blocks the current (synchronous) thread on `fut` by spinning up a
/// throwaway, single-threaded Tokio runtime. `proptest!`'s generated test
/// functions are synchronous, so the one property test that needs to drive
/// an async `HardenedResolver::resolve` call
/// (`test_property_hardened_resolver_agrees_with_is_blocked_address_for_loopback_v4`)
/// uses this instead of `#[tokio::test]`.
fn block_on<F: Future>(fut: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("build a throwaway Tokio runtime for a property test")
        .block_on(fut)
}

/// Deterministic, fully test-controlled `reqwest::dns::Resolve`
/// implementation — the DNS-rebinding-proof methodology this crate's test
/// suite uses (see the module doc comment on why a hand-rolled fake, rather
/// than any real DNS infrastructure or declarative mock library, is
/// necessary here). Each call to `resolve` returns the next entry from a
/// fixed, pre-configured sequence of canned results (repeating the last
/// entry once the sequence is exhausted), so a test can express "resolves to
/// a public-looking address on an earlier call, a loopback/private address
/// on a later call for the same name" — exactly the DNS-rebinding shape —
/// without depending on any real DNS record, entirely offline and
/// deterministic.
#[derive(Clone)]
struct FakeResolver {
    /// The canned address lists returned in call order.
    responses: Arc<Vec<Vec<SocketAddr>>>,
    /// Number of times `resolve` has been called so far.
    call_count: Arc<AtomicUsize>,
}

impl FakeResolver {
    /// Builds a `FakeResolver` that returns `responses[0]` on the first
    /// call, `responses[1]` on the second, and so on, repeating the final
    /// entry for any call beyond the sequence's length.
    fn new(responses: Vec<Vec<SocketAddr>>) -> Self {
        assert!(
            !responses.is_empty(),
            "FakeResolver needs at least one canned response"
        );
        Self {
            responses: Arc::new(responses),
            call_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Builds a `FakeResolver` that always resolves to the single address
    /// `addr`, on every call.
    fn single(addr: SocketAddr) -> Self {
        Self::new(vec![vec![addr]])
    }

    /// Builds a `FakeResolver` that always resolves to exactly `addrs`
    /// (more than one address per lookup), on every call.
    fn single_many(addrs: Vec<SocketAddr>) -> Self {
        Self::new(vec![addrs])
    }

    /// Number of `resolve` invocations observed so far — used to prove a
    /// client actually consulted this resolver rather than silently
    /// ignoring it.
    fn call_count(&self) -> usize {
        self.call_count.load(Ordering::SeqCst)
    }
}

impl reqwest::dns::Resolve for FakeResolver {
    fn resolve(&self, _name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let index = self.call_count.fetch_add(1, Ordering::SeqCst);
        let responses = self.responses.clone();
        Box::pin(async move {
            let chosen = responses
                .get(index)
                .or_else(|| responses.last())
                .expect("FakeResolver always has at least one response")
                .clone();
            Ok(Box::new(chosen.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// A minimal raw-socket HTTP test double giving full byte-level control over
/// connection lifetime and response framing — see the module doc comment
/// for why this crate's own `tokio::net::TcpListener`-based double, rather
/// than a declarative mock-HTTP-server library, backs every test in this
/// file.
struct TestServer {
    /// The address this server is actually listening on.
    addr: SocketAddr,
    /// Number of connections accepted so far.
    accept_count: Arc<AtomicUsize>,
    /// The background task driving the accept loop, aborted on `Drop` so
    /// tests don't leak listening sockets/tasks past their own scope.
    task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    /// Number of TCP connections this server has accepted so far — used to
    /// prove a blocked/not-followed target was never even contacted.
    fn accept_count(&self) -> usize {
        self.accept_count.load(Ordering::SeqCst)
    }

    /// Builds an absolute `http://` URL against this server's bound address
    /// and `path`.
    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Spawns a `TestServer` bound to an OS-assigned local port. For every
/// accepted connection, `handler` is invoked with the raw `TcpStream` and is
/// responsible for reading/discarding the request and writing whatever
/// response bytes the test needs — including, deliberately, responses that
/// never complete (see `respond_forever`/`respond_never` below).
async fn spawn_test_server<F, Fut>(handler: F) -> TestServer
where
    F: Fn(TcpStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind local raw-socket test server");
    let addr = listener.local_addr().expect("local test server address");
    let accept_count = Arc::new(AtomicUsize::new(0));
    let accept_count_for_task = accept_count.clone();
    let handler = Arc::new(handler);
    let task = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            accept_count_for_task.fetch_add(1, Ordering::SeqCst);
            let handler = handler.clone();
            tokio::spawn(async move {
                handler(stream).await;
            });
        }
    });
    TestServer {
        addr,
        accept_count,
        task,
    }
}

/// Reads and discards request bytes until a full header block (`"\r\n\r\n"`)
/// has been seen, the client closes its side first, or a generous byte cap
/// is hit. Best-effort only — none of these tests depend on the request's
/// own method, path, or body.
async fn drain_request(stream: &mut TcpStream) {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                buf.push(byte[0]);
                if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
                    return;
                }
                if buf.len() > 16 * 1024 {
                    return;
                }
            }
        }
    }
}

/// Writes a complete, fixed-size HTTP/1.1 response (`status_line`, an
/// explicit `Content-Length`, then `body`) and closes the connection — the
/// "ordinary, well-behaved server" case most tests build on.
async fn respond_with_fixed_body(mut stream: TcpStream, status_line: &str, body: &[u8]) {
    drain_request(&mut stream).await;
    let header = format!(
        "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

/// Like `respond_with_fixed_body`, but waits `delay` before writing anything
/// — used by the timeout boundary tests.
async fn respond_after_delay(mut stream: TcpStream, delay: Duration, body: &'static [u8]) {
    drain_request(&mut stream).await;
    tokio::time::sleep(delay).await;
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.shutdown().await;
}

/// Writes a `302 Found` response naming `location` and closes the
/// connection.
async fn respond_with_redirect(mut stream: TcpStream, location: &str) {
    drain_request(&mut stream).await;
    let header = format!(
        "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(header.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Accepts the connection and never writes a single byte, simulating a
/// tracker that hangs instead of responding — used by the timeout tests.
/// Reads from the client until it closes the socket (which happens once the
/// client-side timeout fires), at which point `read` returns `Ok(0)` and
/// this handler exits, so the background task doesn't leak.
async fn respond_never(mut stream: TcpStream) {
    let mut sink = [0u8; 64];
    loop {
        match stream.read(&mut sink).await {
            Ok(0) | Err(_) => break,
            Ok(_) => continue,
        }
    }
}

/// Writes valid HTTP/1.1 response headers with **no** `Content-Length` and
/// **no** `Transfer-Encoding` — so, per RFC 7230 §3.3.3, body framing is
/// "read until the connection closes" — then writes `chunk` repeatedly,
/// forever, with a short delay between writes. This connection is never
/// closed by the server. Used to prove the response-size cap aborts the
/// read *while streaming*: a client that buffered the full body before
/// checking its size would never return, since this server never finishes
/// sending.
async fn respond_forever(mut stream: TcpStream, chunk: &'static [u8]) {
    drain_request(&mut stream).await;
    if stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.is_err() {
        return;
    }
    loop {
        if stream.write_all(chunk).await.is_err() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

// ---------------------------------------------------------------------------
// Tier 1: specification / happy-path tests
// ---------------------------------------------------------------------------

#[test]
fn test_build_hardened_client_accepts_a_valid_https_profile() {
    let profile = TrackerProfile::Jira {
        base_url: "https://issues.example.com".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    };

    assert!(build_hardened_client(&profile).is_ok());
}

#[test]
fn test_build_hardened_client_accepts_linear_profile_with_no_base_url() {
    let profile = TrackerProfile::Linear {
        auth_token_env: "LINEAR_TOKEN".to_string(),
    };

    assert!(build_hardened_client(&profile).is_ok());
}

#[test]
fn test_build_github_exempt_client_succeeds() {
    assert!(build_github_exempt_client().is_ok());
}

/// Proves `build_github_exempt_client`'s own construction logic (not merely
/// `build_client_with_hardening`'s, which another test already covers)
/// actually wires in `redirect::Policy::none()`, by driving a real request
/// through the client it returns. A mutation that replaces this function's
/// body with `Ok(Default::default())` (a plain `reqwest::Client`, which
/// follows up to 10 redirects by default) still satisfies
/// `test_build_github_exempt_client_succeeds`'s bare `.is_ok()` check, since
/// `reqwest::Client::default()` builds successfully — only a behavioural
/// check against the client this function actually returns can distinguish
/// the two.
#[tokio::test]
async fn test_build_github_exempt_client_never_follows_a_redirect_response() {
    let target = spawn_test_server(|stream| {
        respond_with_fixed_body(stream, "HTTP/1.1 200 OK", b"should-never-be-reached")
    })
    .await;
    let target_url = target.url("/final");
    let origin = spawn_test_server(move |stream| {
        let location = target_url.clone();
        async move { respond_with_redirect(stream, &location).await }
    })
    .await;
    let client = build_github_exempt_client().expect("client");

    let response = send_and_read_capped(client.get(origin.url("/start")))
        .await
        .expect("the 302 response itself must be returned to the caller, not an error");

    assert_eq!(response.status, reqwest::StatusCode::FOUND);
    assert_eq!(
        target.accept_count(),
        0,
        "build_github_exempt_client's own client must never follow the redirect to the second \
         server, even though points 1 and 3 are exempted"
    );
}

#[tokio::test]
async fn test_round_trip_against_local_server_returns_status_and_body() {
    let server = spawn_test_server(|stream| {
        respond_with_fixed_body(stream, "HTTP/1.1 200 OK", b"hello-tracker")
    })
    .await;
    let client = build_client_with_hardening(None, false, Duration::from_secs(5)).expect("client");

    let response = send_and_read_capped(client.get(server.url("/")))
        .await
        .expect("request against a live, well-behaved server must succeed");

    assert_eq!(response.status, reqwest::StatusCode::OK);
    assert_eq!(response.body, b"hello-tracker");
}

#[test]
fn test_capped_response_equality_is_sensitive_to_body() {
    let a = CappedResponse {
        status: reqwest::StatusCode::OK,
        body: vec![1, 2, 3],
    };
    let b = CappedResponse {
        status: reqwest::StatusCode::OK,
        body: vec![1, 2, 4],
    };

    assert_ne!(a, b);
}

#[test]
fn test_capped_response_equality_is_sensitive_to_status() {
    let a = CappedResponse {
        status: reqwest::StatusCode::OK,
        body: vec![1, 2, 3],
    };
    let b = CappedResponse {
        status: reqwest::StatusCode::NOT_FOUND,
        body: vec![1, 2, 3],
    };

    assert_ne!(a, b);
}

#[tokio::test]
async fn test_revalidate_redirect_target_accepts_an_https_target_resolving_to_a_public_address() {
    let resolver = HardenedResolver::with_inner(FakeResolver::single(SocketAddr::new(
        v4(93, 184, 216, 34),
        443,
    )));

    let result = revalidate_redirect_target("https://safe.example.test/path", &resolver).await;

    assert!(result.is_ok());
}

// ---------------------------------------------------------------------------
// Tier 2: is_blocked_address — per-range boundary tests
// ---------------------------------------------------------------------------

#[test]
fn test_is_blocked_address_rejects_loopback_v4_range_start() {
    assert_blocked(v4(127, 0, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_loopback_v4_range_end() {
    assert_blocked(v4(127, 255, 255, 255));
}

#[test]
fn test_is_blocked_address_rejects_loopback_v4_conventional_address() {
    assert_blocked(v4(127, 0, 0, 1));
}

#[test]
fn test_is_blocked_address_allows_address_just_below_loopback_v4_range() {
    assert_allowed(v4(126, 255, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_above_loopback_v4_range() {
    assert_allowed(v4(128, 0, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_link_local_v4_range_start() {
    assert_blocked(v4(169, 254, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_link_local_v4_range_end() {
    assert_blocked(v4(169, 254, 255, 255));
}

#[test]
fn test_is_blocked_address_rejects_cloud_metadata_address() {
    assert_blocked(v4(169, 254, 169, 254));
}

#[test]
fn test_is_blocked_address_allows_address_just_below_link_local_v4_range() {
    assert_allowed(v4(169, 253, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_above_link_local_v4_range() {
    assert_allowed(v4(169, 255, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_private_10_range_start() {
    assert_blocked(v4(10, 0, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_private_10_range_end() {
    assert_blocked(v4(10, 255, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_below_private_10_range() {
    assert_allowed(v4(9, 255, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_above_private_10_range() {
    assert_allowed(v4(11, 0, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_private_172_range_start() {
    assert_blocked(v4(172, 16, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_private_172_range_end() {
    assert_blocked(v4(172, 31, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_below_private_172_range() {
    assert_allowed(v4(172, 15, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_above_private_172_range() {
    assert_allowed(v4(172, 32, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_private_192_168_range_start() {
    assert_blocked(v4(192, 168, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_private_192_168_range_end() {
    assert_blocked(v4(192, 168, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_below_private_192_168_range() {
    assert_allowed(v4(192, 167, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_above_private_192_168_range() {
    assert_allowed(v4(192, 169, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_loopback_v6() {
    assert_blocked(IpAddr::V6(Ipv6Addr::LOCALHOST));
}

#[test]
fn test_is_blocked_address_allows_v6_address_adjacent_to_loopback() {
    assert_allowed(v6([0, 0, 0, 0, 0, 0, 0, 2]));
}

#[test]
fn test_is_blocked_address_rejects_link_local_v6_range_start() {
    assert_blocked(v6([0xfe80, 0, 0, 0, 0, 0, 0, 0]));
}

#[test]
fn test_is_blocked_address_rejects_link_local_v6_range_end() {
    assert_blocked(v6([
        0xfebf, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
    ]));
}

#[test]
fn test_is_blocked_address_allows_v6_address_just_below_link_local_range() {
    assert_allowed(v6([
        0xfe7f, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
    ]));
}

#[test]
fn test_is_blocked_address_allows_v6_address_just_above_link_local_range() {
    assert_allowed(v6([0xfec0, 0, 0, 0, 0, 0, 0, 0]));
}

#[test]
fn test_is_blocked_address_rejects_unique_local_v6_range_start() {
    assert_blocked(v6([0xfc00, 0, 0, 0, 0, 0, 0, 0]));
}

#[test]
fn test_is_blocked_address_rejects_unique_local_v6_range_end() {
    assert_blocked(v6([
        0xfdff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
    ]));
}

#[test]
fn test_is_blocked_address_allows_v6_address_just_below_unique_local_range() {
    assert_allowed(v6([
        0xfbff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff, 0xffff,
    ]));
}

#[test]
fn test_is_blocked_address_allows_v6_address_just_above_unique_local_range() {
    assert_allowed(v6([0xfe00, 0, 0, 0, 0, 0, 0, 0]));
}

#[test]
fn test_is_blocked_address_allows_public_v4_address() {
    assert_allowed(v4(8, 8, 8, 8));
}

#[test]
fn test_is_blocked_address_allows_another_public_v4_address() {
    assert_allowed(v4(1, 1, 1, 1));
}

#[test]
fn test_is_blocked_address_allows_public_v6_address() {
    assert_allowed(v6([0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111]));
}

// Not in the §6 point-3 literal range list, but IPv4-mapped-IPv6
// representations of a blocked IPv4 address (`::ffff:a.b.c.d`) are a
// well-known bypass technique for IP-range checks that only inspect the
// "native" address family — a resolver or socket API can hand one back just
// as readily as a bare `Ipv4Addr`. Flagged in this crate's test report as a
// recommended defense-in-depth addition given the threat model's "High"
// severity rating on this exact mitigation, not a literal transcription of
// the §6 bullet list — see the final report for this task.
#[test]
fn test_is_blocked_address_rejects_ipv4_mapped_loopback() {
    // ::ffff:127.0.0.1
    assert_blocked(v6([0, 0, 0, 0, 0, 0xffff, 0x7f00, 0x0001]));
}

#[test]
fn test_is_blocked_address_rejects_ipv4_mapped_cloud_metadata() {
    // ::ffff:169.254.169.254
    assert_blocked(v6([0, 0, 0, 0, 0, 0xffff, 0xa9fe, 0xa9fe]));
}

// `0.0.0.0` is a well-documented SSRF-filter-bypass: on Linux, `connect()`
// to `0.0.0.0` is often treated by the kernel as `127.0.0.1`, so a filter
// that blocks the literal `127.0.0.1` but allows `0.0.0.0` can still be
// routed straight to loopback. The three tests below used to be a single
// `test_is_blocked_address_does_not_panic_on_unspecified_addresses`, which
// only asserted the call didn't panic — never that the address was actually
// blocked. Strengthened here to assert the real verdict, since the weaker
// assertion is exactly what let this gap go unnoticed.
#[test]
fn test_is_blocked_address_rejects_ipv4_unspecified_address() {
    assert_blocked(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
}

#[test]
fn test_is_blocked_address_rejects_address_inside_the_unspecified_v4_block() {
    assert_blocked(v4(0, 0, 0, 1));
}

#[test]
fn test_is_blocked_address_rejects_ipv6_unspecified_address() {
    assert_blocked(IpAddr::V6(Ipv6Addr::UNSPECIFIED));
}

// `100.64.0.0/10` (RFC 6598 shared/carrier-grade-NAT address space) is not
// in the literal §6 point-3 range list, but Alibaba Cloud's
// instance-metadata endpoint (`100.100.100.200`) falls inside it — directly
// analogous to the already-blocked `169.254.169.254` AWS/Azure/GCP metadata
// address, just for a different cloud provider. The spec's own rationale
// for blocking `169.254.0.0/16` extends naturally to this range.
#[test]
fn test_is_blocked_address_rejects_cgnat_range_start() {
    assert_blocked(v4(100, 64, 0, 0));
}

#[test]
fn test_is_blocked_address_rejects_cgnat_range_end() {
    assert_blocked(v4(100, 127, 255, 255));
}

#[test]
fn test_is_blocked_address_rejects_alibaba_cloud_metadata_address() {
    assert_blocked(v4(100, 100, 100, 200));
}

#[test]
fn test_is_blocked_address_allows_address_just_below_cgnat_range() {
    assert_allowed(v4(100, 63, 255, 255));
}

#[test]
fn test_is_blocked_address_allows_address_just_above_cgnat_range() {
    assert_allowed(v4(100, 128, 0, 0));
}

// Legacy IPv4-in-IPv6 embedding schemes other than IPv4-mapped
// (`::ffff:a.b.c.d`, already handled above): IPv4-compatible (deprecated,
// no `ffff` marker segment), 6to4 (`2002::/16`, embedding the IPv4 address
// in the 32 bits immediately following the `2002:` prefix), and the NAT64
// well-known prefix (`64:ff9b::/96`, embedding the IPv4 address in the
// trailing 32 bits). None of these are in the literal §6 point-3 range
// list, but each is a well-known mechanism for smuggling a blocked IPv4
// address past a check that only inspects the "native" IPv6 ranges.
#[test]
fn test_is_blocked_address_rejects_deprecated_ipv4_compatible_loopback() {
    // ::127.0.0.1 — first 96 bits zero, trailing 32 bits carry the IPv4
    // address directly (no `ffff` marker segment, unlike the IPv4-mapped
    // form already handled by `to_ipv4_mapped`).
    assert_blocked(v6([0, 0, 0, 0, 0, 0, 0x7f00, 0x0001]));
}

#[test]
fn test_is_blocked_address_rejects_6to4_encoded_private_address() {
    // 2002:0a00:0001:: is the 6to4 encoding of 10.0.0.1 (private).
    assert_blocked(v6([0x2002, 0x0a00, 0x0001, 0, 0, 0, 0, 0]));
}

#[test]
fn test_is_blocked_address_allows_6to4_encoded_public_address() {
    // 2002:0808:0808:: is the 6to4 encoding of 8.8.8.8 (public). Only the
    // embedded address's own blocked-ness should matter, not "all 6to4
    // traffic is suspicious" — overcorrecting here would block legitimate
    // 6to4 traffic to any public destination.
    assert_allowed(v6([0x2002, 0x0808, 0x0808, 0, 0, 0, 0, 0]));
}

#[test]
fn test_is_blocked_address_rejects_nat64_encoded_loopback_address() {
    // 64:ff9b::7f00:1 is the NAT64 well-known-prefix encoding of 127.0.0.1
    // (0x7f00_0001 across the trailing two 16-bit segments).
    assert_blocked(v6([0x0064, 0xff9b, 0, 0, 0, 0, 0x7f00, 0x0001]));
}

/// Direct, exact-octet test of `ipv4_from_segments` (mutation-kill test —
/// cargo-mutants found this uncaught via every `is_blocked_address`-level
/// legacy-encoding test above: each of those probes a loopback/private/
/// public *address*, and every one of them happens to use a `low` segment
/// of `0x0001` or a `high`/`low` segment whose mutated-vs-correct octet
/// value still falls inside the same blocked/allowed verdict — e.g.
/// swapping `(high & 0xff)` for `(high | 0xff)` turns octet 2 of
/// `127.0.0.1` into `255`, but `127.255.0.1` is *still* loopback, so the
/// mutant is invisible at the `is_blocked_address` level even though the
/// extracted byte is wrong). Using four segment values with no shared
/// nibble (`0x1234`, `0x5678`) means every one of `ipv4_from_segments`'s
/// four extraction expressions (`>>`/`<<`, `&`/`|`/`^`, for both `high` and
/// `low`) produces a provably distinct wrong octet under every mutation
/// cargo-mutants generates for this function, regardless of any blocked-
/// range coincidence.
#[test]
fn test_ipv4_from_segments_extracts_the_exact_octets_from_distinct_nibbles() {
    let addr = ipv4_from_segments(0x1234, 0x5678);
    assert_eq!(
        addr,
        Ipv4Addr::new(0x12, 0x34, 0x56, 0x78),
        "expected the high segment's two bytes and the low segment's two bytes to be extracted \
         verbatim, in order, as the four IPv4 octets"
    );
}

// Broadcast (`255.255.255.255`) and multicast (`224.0.0.0/4` IPv4,
// `ff00::/8` IPv6) are not in the literal §6 point-3 range list either, but
// a TCP connect to any of them isn't a meaningful way to reach an internal
// service, so closing them off is cheap defense-in-depth while already in
// this code.
#[test]
fn test_is_blocked_address_rejects_ipv4_broadcast_address() {
    assert_blocked(v4(255, 255, 255, 255));
}

#[test]
fn test_is_blocked_address_rejects_ipv4_multicast_address() {
    assert_blocked(v4(224, 0, 0, 1));
}

#[test]
fn test_is_blocked_address_rejects_ipv6_multicast_address() {
    assert_blocked(v6([0xff02, 0, 0, 0, 0, 0, 0, 0x0001]));
}

// ---------------------------------------------------------------------------
// Tier 2: HardenedResolver filtering semantics, including DNS rebinding
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_hardened_resolver_allows_a_single_public_address() {
    let public = SocketAddr::new(v4(93, 184, 216, 34), 0);
    let resolver = HardenedResolver::with_inner(FakeResolver::single(public));
    let name: reqwest::dns::Name = "allowed.example.test".parse().expect("valid dns name");

    let resolved: Vec<SocketAddr> = resolver
        .resolve(name)
        .await
        .expect("a single public address must resolve successfully")
        .collect();

    assert_eq!(resolved, vec![public]);
}

#[tokio::test]
async fn test_hardened_resolver_rejects_a_single_loopback_address() {
    let loopback = SocketAddr::new(v4(127, 0, 0, 1), 0);
    let resolver = HardenedResolver::with_inner(FakeResolver::single(loopback));
    let name: reqwest::dns::Name = "blocked.example.test".parse().expect("valid dns name");

    let result = resolver.resolve(name).await;

    assert!(
        result.is_err(),
        "a loopback-only resolution must be rejected"
    );
}

#[tokio::test]
async fn test_hardened_resolver_rejects_a_single_cloud_metadata_address() {
    let metadata = SocketAddr::new(v4(169, 254, 169, 254), 0);
    let resolver = HardenedResolver::with_inner(FakeResolver::single(metadata));
    let name: reqwest::dns::Name = "metadata.example.test".parse().expect("valid dns name");

    let result = resolver.resolve(name).await;

    assert!(
        result.is_err(),
        "a metadata-address-only resolution must be rejected"
    );
}

#[tokio::test]
async fn test_hardened_resolver_filters_blocked_addresses_from_a_mixed_result() {
    let allowed = SocketAddr::new(v4(93, 184, 216, 34), 0);
    let blocked = SocketAddr::new(v4(127, 0, 0, 1), 0);
    let resolver = HardenedResolver::with_inner(FakeResolver::single_many(vec![blocked, allowed]));
    let name: reqwest::dns::Name = "mixed.example.test".parse().expect("valid dns name");

    let resolved: Vec<SocketAddr> = resolver
        .resolve(name)
        .await
        .expect("at least one allowed address must still resolve")
        .collect();

    assert_eq!(
        resolved,
        vec![allowed],
        "the blocked address must be filtered out, not merely tolerated alongside the allowed one"
    );
}

#[tokio::test]
async fn test_hardened_resolver_rejects_when_every_resolved_address_is_blocked() {
    let resolver = HardenedResolver::with_inner(FakeResolver::single_many(vec![
        SocketAddr::new(v4(127, 0, 0, 1), 0),
        SocketAddr::new(v4(169, 254, 169, 254), 0),
    ]));
    let name: reqwest::dns::Name = "all-blocked.example.test".parse().expect("valid dns name");

    let result = resolver.resolve(name).await;

    assert!(result.is_err());
}

/// Asserts the exact text [`AllResolvedAddressesBlockedError`]'s `Display`
/// impl produces, rather than only ever checking `.is_err()` on the
/// `Box<dyn Error>` it gets boxed into. A mutation that replaces the `fmt`
/// body with `Ok(Default::default())` (writing nothing at all) still
/// satisfies every `result.is_err()` assertion elsewhere in this file, since
/// the error value itself is unaffected — only its rendered message is
/// empty — so this test is the only one that can distinguish the two.
#[test]
fn test_all_resolved_addresses_blocked_error_display_text_is_informative() {
    let err = AllResolvedAddressesBlockedError;

    let rendered = err.to_string();

    assert_eq!(
        rendered,
        "every DNS-resolved address for this host is blocked (loopback/link-local/private/cloud-metadata)"
    );
}

#[tokio::test]
async fn test_hardened_resolver_blocks_a_rebind_from_public_to_loopback_on_a_later_resolution() {
    // Simulates a hostname whose A record is swapped between an earlier
    // ("config-time") lookup and a later ("request-time") lookup — the
    // defining shape of a DNS-rebinding attack. A hostname-string check
    // performed once would never see the second, unsafe value; this test
    // drives the same `HardenedResolver` through two successive calls for
    // the same name to prove the filter re-runs every time, not just once.
    let public = SocketAddr::new(v4(93, 184, 216, 34), 0);
    let loopback = SocketAddr::new(v4(127, 0, 0, 1), 0);
    let resolver =
        HardenedResolver::with_inner(FakeResolver::new(vec![vec![public], vec![loopback]]));

    let first_name: reqwest::dns::Name = "rebinding.example.test".parse().expect("valid dns name");
    let first = resolver.resolve(first_name).await;
    assert!(
        first.is_ok(),
        "the first (config-time) resolution to a public address must be allowed"
    );

    let second_name: reqwest::dns::Name = "rebinding.example.test".parse().expect("valid dns name");
    let second = resolver.resolve(second_name).await;
    assert!(
        second.is_err(),
        "the second (request-time) resolution to a loopback address must be blocked — proving the \
         check re-runs on every resolution rather than caching/trusting the first result"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: resolver wiring, DNS-rebinding-safe blocking, end to end
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_build_client_with_hardening_actually_consults_the_supplied_resolver() {
    let server = spawn_test_server(|stream| {
        respond_with_fixed_body(stream, "HTTP/1.1 200 OK", b"via-fake-resolver")
    })
    .await;
    let fake = FakeResolver::single(server.addr);
    let resolver: Arc<dyn reqwest::dns::Resolve> = Arc::new(fake.clone());
    let client =
        build_client_with_hardening(Some(resolver), false, Duration::from_secs(5)).expect("client");
    let url = format!(
        "http://resolver-wiring.example.test:{}/",
        server.addr.port()
    );

    let response = send_and_read_capped(client.get(&url))
        .await
        .expect("a request routed through the fake resolver to the live local server must succeed");

    assert_eq!(response.body, b"via-fake-resolver");
    assert!(
        fake.call_count() >= 1,
        "the supplied resolver must actually be consulted by the client, not silently ignored"
    );
}

#[tokio::test]
async fn test_hardened_client_blocks_a_request_whose_resolved_address_is_loopback_even_though_the_server_is_live(
) {
    let server = spawn_test_server(|stream| {
        respond_with_fixed_body(stream, "HTTP/1.1 200 OK", b"should-never-be-seen")
    })
    .await;
    let fake = FakeResolver::single(server.addr); // 127.0.0.1:PORT — blocked
    let resolver: Arc<dyn reqwest::dns::Resolve> = Arc::new(HardenedResolver::with_inner(fake));
    let client =
        build_client_with_hardening(Some(resolver), false, Duration::from_secs(5)).expect("client");
    let url = format!("http://blocked-by-dns.example.test:{}/", server.addr.port());

    let result = with_test_bound(
        send_and_read_capped(client.get(&url)),
        Duration::from_secs(3),
    )
    .await;

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "a request whose resolved address is loopback must be blocked, even though the target \
         server is alive and would respond; got {result:?}"
    );
    assert_eq!(
        server.accept_count(),
        0,
        "the client must never even attempt a TCP connect to a blocked resolved address"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: redirect never followed
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_hardened_client_never_follows_a_redirect_response() {
    let target = spawn_test_server(|stream| {
        respond_with_fixed_body(stream, "HTTP/1.1 200 OK", b"should-never-be-reached")
    })
    .await;
    let target_url = target.url("/final");
    let origin = spawn_test_server(move |stream| {
        let location = target_url.clone();
        async move { respond_with_redirect(stream, &location).await }
    })
    .await;
    let client = build_client_with_hardening(None, false, Duration::from_secs(5)).expect("client");

    let response = send_and_read_capped(client.get(origin.url("/start")))
        .await
        .expect("the 302 response itself must be returned to the caller, not an error");

    assert_eq!(response.status, reqwest::StatusCode::FOUND);
    assert_eq!(
        target.accept_count(),
        0,
        "the client must never follow the redirect to the second server"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: per-request timeout boundary
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_request_against_a_never_responding_server_fails_once_the_timeout_elapses() {
    let server = spawn_test_server(respond_never).await;
    let client =
        build_client_with_hardening(None, false, Duration::from_millis(200)).expect("client");

    let started = Instant::now();
    let result = with_test_bound(
        send_and_read_capped(client.get(server.url("/"))),
        Duration::from_secs(5),
    )
    .await;
    let elapsed = started.elapsed();

    assert!(matches!(result, Err(IssueTrackerError::RequestFailed(_))));
    assert!(
        elapsed < Duration::from_secs(2),
        "expected the configured 200ms per-request timeout to fire well before the 5s test-level \
         safety bound; took {elapsed:?} instead, suggesting no timeout is applied"
    );
}

#[tokio::test]
async fn test_request_completing_comfortably_within_the_timeout_succeeds() {
    let server = spawn_test_server(|stream| {
        respond_after_delay(stream, Duration::from_millis(20), b"on-time")
    })
    .await;
    let client =
        build_client_with_hardening(None, false, Duration::from_millis(500)).expect("client");

    let response = send_and_read_capped(client.get(server.url("/")))
        .await
        .expect("a response well within the timeout must succeed");

    assert_eq!(response.body, b"on-time");
}

#[tokio::test]
async fn test_request_exceeding_the_timeout_by_a_small_margin_fails() {
    let server = spawn_test_server(|stream| {
        respond_after_delay(stream, Duration::from_millis(600), b"too-late")
    })
    .await;
    let client =
        build_client_with_hardening(None, false, Duration::from_millis(150)).expect("client");

    let result = with_test_bound(
        send_and_read_capped(client.get(server.url("/"))),
        Duration::from_secs(5),
    )
    .await;

    assert!(matches!(result, Err(IssueTrackerError::RequestFailed(_))));
}

// ---------------------------------------------------------------------------
// Tier 2: response-size cap, boundary and during-streaming enforcement
// ---------------------------------------------------------------------------

/// Pins the exact value of [`MAX_RESPONSE_BODY_BYTES`] (1 MiB), rather than
/// only exercising it indirectly through [`send_and_read_capped_with_limit`]
/// with an arbitrary small limit. Every other test in this block parameterises
/// the limit explicitly and so would not notice if the production constant
/// itself silently changed (e.g. `1024 * 1024` becoming `1024 + 1024`, a
/// mutation cargo-mutants found survives every other test here) — only
/// [`send_and_read_capped`] (not `_with_limit`) actually consults this
/// constant, and no other test calls it with a response large enough to
/// distinguish the two.
#[test]
fn test_max_response_body_bytes_is_exactly_one_mebibyte() {
    assert_eq!(MAX_RESPONSE_BODY_BYTES, 1024 * 1024);
}

#[tokio::test]
async fn test_send_and_read_capped_returns_body_when_well_under_the_limit() {
    let server =
        spawn_test_server(|stream| respond_with_fixed_body(stream, "HTTP/1.1 200 OK", b"short"))
            .await;
    let client = build_client_with_hardening(None, false, Duration::from_secs(5)).expect("client");

    let response = send_and_read_capped_with_limit(client.get(server.url("/")), 1024)
        .await
        .expect("a body well under the limit must succeed");

    assert_eq!(response.body, b"short");
}

#[tokio::test]
async fn test_send_and_read_capped_accepts_a_body_exactly_at_the_limit() {
    let body = vec![b'x'; 16];
    let server = spawn_test_server(move |stream| {
        let body = body.clone();
        async move { respond_with_fixed_body(stream, "HTTP/1.1 200 OK", &body).await }
    })
    .await;
    let client = build_client_with_hardening(None, false, Duration::from_secs(5)).expect("client");

    let response = send_and_read_capped_with_limit(client.get(server.url("/")), 16)
        .await
        .expect("a body exactly at the cap must still be accepted");

    assert_eq!(response.body.len(), 16);
}

#[tokio::test]
async fn test_send_and_read_capped_rejects_a_body_one_byte_over_the_limit() {
    let body = vec![b'x'; 17];
    let server = spawn_test_server(move |stream| {
        let body = body.clone();
        async move { respond_with_fixed_body(stream, "HTTP/1.1 200 OK", &body).await }
    })
    .await;
    let client = build_client_with_hardening(None, false, Duration::from_secs(5)).expect("client");

    let result = send_and_read_capped_with_limit(client.get(server.url("/")), 16).await;

    assert!(matches!(result, Err(IssueTrackerError::RequestFailed(_))));
}

#[tokio::test]
async fn test_send_and_read_capped_aborts_during_streaming_not_after_full_buffering() {
    // This server writes small chunks forever and never closes the
    // connection — a client that buffered the full body before checking its
    // size would never return at all. Bounding the call with a generous
    // external timeout and asserting it completes well inside that bound
    // (and well before the configured *client* timeout, which is set much
    // larger here specifically so it cannot be the thing that rescues a
    // non-streaming implementation) is how this test proves the cap is
    // enforced incrementally, during the read.
    let server = spawn_test_server(|stream| respond_forever(stream, b"0123456789")).await;
    let client = build_client_with_hardening(None, false, Duration::from_secs(30)).expect("client");

    let started = Instant::now();
    let result = with_test_bound(
        send_and_read_capped_with_limit(client.get(server.url("/")), 32),
        Duration::from_secs(5),
    )
    .await;
    let elapsed = started.elapsed();

    assert!(
        matches!(result, Err(IssueTrackerError::RequestFailed(_))),
        "a response that exceeds the cap must fail, even though the server never finishes sending; \
         got {result:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "expected the cap to abort the read within a handful of chunks (milliseconds); took \
         {elapsed:?} instead, which is consistent with attempting to buffer the (never-ending) body \
         in full before ever checking its size"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: HTTPS-only enforcement at the client layer
// ---------------------------------------------------------------------------

#[test]
fn test_build_hardened_client_rejects_a_non_https_profile_base_url() {
    let profile = TrackerProfile::AzureDevOps {
        base_url: "http://ado.example.com".to_string(),
        auth_token_env: "ADO_PAT".to_string(),
    };

    let result = build_hardened_client(&profile);

    assert!(matches!(
        result,
        Err(IssueTrackerError::InvalidConfiguration(_))
    ));
}

#[tokio::test]
async fn test_build_hardened_client_rejects_a_plaintext_request_to_a_live_reachable_server() {
    let server = spawn_test_server(|stream| {
        respond_with_fixed_body(
            stream,
            "HTTP/1.1 200 OK",
            b"should-not-be-reachable-over-plain-http",
        )
    })
    .await;
    let permissive_client =
        build_client_with_hardening(None, false, Duration::from_secs(5)).expect("client");
    let hardened_profile = TrackerProfile::Jira {
        base_url: "https://issues.example.com".to_string(),
        auth_token_env: "JIRA_TOKEN".to_string(),
    };
    let hardened_client = build_hardened_client(&hardened_profile).expect("client");
    let url = server.url("/"); // plain http://127.0.0.1:PORT/

    let permissive_result = send_and_read_capped(permissive_client.get(&url)).await;
    let hardened_result = send_and_read_capped(hardened_client.get(&url)).await;

    assert!(
        permissive_result.is_ok(),
        "sanity check failed: the live plaintext server must be reachable when https_only is not set"
    );
    assert!(
        matches!(hardened_result, Err(IssueTrackerError::RequestFailed(_))),
        "build_hardened_client's https_only enforcement must reject a plaintext request to the \
         exact same, live, reachable server the permissive client just succeeded against; got \
         {hardened_result:?}"
    );
}

// ---------------------------------------------------------------------------
// Tier 2: revalidate_redirect_target (defence-in-depth, §6 point 6)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_revalidate_redirect_target_rejects_a_plain_http_target() {
    let resolver = HardenedResolver::with_inner(FakeResolver::single(SocketAddr::new(
        v4(93, 184, 216, 34),
        80,
    )));

    let result = revalidate_redirect_target("http://insecure.example.test/path", &resolver).await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_revalidate_redirect_target_rejects_a_target_resolving_to_a_loopback_address() {
    let resolver =
        HardenedResolver::with_inner(FakeResolver::single(SocketAddr::new(v4(127, 0, 0, 1), 443)));

    let result = revalidate_redirect_target("https://blocked.example.test/path", &resolver).await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_revalidate_redirect_target_rejects_a_target_resolving_to_cloud_metadata() {
    let resolver = HardenedResolver::with_inner(FakeResolver::single(SocketAddr::new(
        v4(169, 254, 169, 254),
        443,
    )));

    let result = revalidate_redirect_target("https://metadata.example.test/path", &resolver).await;

    assert!(result.is_err());
}

#[tokio::test]
async fn test_revalidate_redirect_target_rejects_when_only_one_of_several_resolved_addresses_is_blocked(
) {
    // A plain `FakeResolver`, not wrapped in `HardenedResolver` — proves the
    // `any`-blocked check inside `revalidate_redirect_target` itself is what
    // rejects this, not `HardenedResolver`'s own pre-filtering (which would
    // otherwise mask the bug this test guards: see http.rs's updated doc
    // comment on `revalidate_redirect_target`).
    let resolver = FakeResolver::single_many(vec![
        SocketAddr::new(v4(93, 184, 216, 34), 443),
        SocketAddr::new(v4(127, 0, 0, 1), 443),
    ]);

    let result = revalidate_redirect_target("https://mixed.example.test/path", &resolver).await;

    assert!(
        result.is_err(),
        "a redirect target resolving to even one blocked address among several must be rejected, \
         not accepted because another resolved address looks public; got {result:?}"
    );
}

#[tokio::test]
async fn test_revalidate_redirect_target_rejects_a_malformed_location() {
    let resolver = HardenedResolver::with_inner(FakeResolver::single(SocketAddr::new(
        v4(93, 184, 216, 34),
        443,
    )));

    let result = revalidate_redirect_target("not a url at all", &resolver).await;

    assert!(result.is_err());
}

// ---------------------------------------------------------------------------
// Tier 2: build_url_with_path_segments (shared path-segment URL builder,
// extracted from the `azure_devops` adapter in Task 9.1's Refactor pass —
// see docs/catalog.md's `build_url_with_path_segments` entry)
// ---------------------------------------------------------------------------

#[test]
fn test_build_url_with_path_segments_joins_segments_in_order() {
    let url = build_url_with_path_segments(
        "https://dev.azure.com",
        &["my-org", "my-project", "_apis", "wit", "workitems", "42"],
    )
    .expect("valid base_url and segments");

    assert_eq!(
        url.as_str(),
        "https://dev.azure.com/my-org/my-project/_apis/wit/workitems/42"
    );
}

#[test]
fn test_build_url_with_path_segments_percent_encodes_a_segment_containing_a_space() {
    let url = build_url_with_path_segments("https://dev.azure.com", &["User Story"])
        .expect("valid base_url and segments");

    assert_eq!(url.as_str(), "https://dev.azure.com/User%20Story");
}

#[test]
fn test_build_url_with_path_segments_never_appends_a_query_parameter() {
    let url = build_url_with_path_segments("https://dev.azure.com", &["a", "b"])
        .expect("valid base_url and segments");

    assert!(url.query().is_none());
}

#[test]
fn test_build_url_with_path_segments_rejects_a_malformed_base_url() {
    let result = build_url_with_path_segments("not a url at all", &["a"]);

    assert!(result.is_err());
}

#[test]
fn test_build_url_with_path_segments_rejects_a_base_url_that_cannot_take_a_relative_path() {
    // A `data:` URL (opaque, non-"special" scheme) has no path-segment
    // structure for `path_segments_mut` to extend — the same failure mode
    // `AzureDevOpsAdapter::new`'s own https-only check already guards
    // against at config-validation time, but this function fails safely on
    // its own regardless of that upstream check.
    let result = build_url_with_path_segments("data:text/plain,hello", &["a"]);

    assert!(result.is_err());
}

#[test]
fn test_build_url_with_path_segments_with_no_segments_leaves_base_url_unchanged() {
    let url = build_url_with_path_segments("https://dev.azure.com/", &[])
        .expect("valid base_url and empty segment list");

    assert_eq!(url.as_str(), "https://dev.azure.com/");
}

// ---------------------------------------------------------------------------
// Tier 2: is_authentication_failure / parse_tracker_response / read_auth_token
// (shared non-GitHub-adapter response-handling tail, extracted from
// `azure_devops.rs`'s module-private copy in the Task 9.2 Refactor pass once
// `jira.rs` confirmed the identical shape — see docs/catalog.md's entries)
// ---------------------------------------------------------------------------

#[derive(Debug, serde::Deserialize, PartialEq, Eq)]
struct TestParsedBody {
    value: String,
}

#[test]
fn test_is_authentication_failure_true_for_unauthorized() {
    assert!(is_authentication_failure(reqwest::StatusCode::UNAUTHORIZED));
}

#[test]
fn test_is_authentication_failure_true_for_forbidden() {
    assert!(is_authentication_failure(reqwest::StatusCode::FORBIDDEN));
}

#[test]
fn test_is_authentication_failure_false_for_success() {
    assert!(!is_authentication_failure(reqwest::StatusCode::OK));
}

#[test]
fn test_is_authentication_failure_false_for_not_found() {
    assert!(!is_authentication_failure(reqwest::StatusCode::NOT_FOUND));
}

#[test]
fn test_is_authentication_failure_false_for_server_error() {
    assert!(!is_authentication_failure(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR
    ));
}

#[test]
fn test_parse_tracker_response_parses_a_successful_json_body() {
    let response = CappedResponse {
        status: reqwest::StatusCode::OK,
        body: br#"{"value":"ok"}"#.to_vec(),
    };

    let parsed: TestParsedBody =
        parse_tracker_response(response, "test tracker", "widget").expect("valid JSON body");

    assert_eq!(
        parsed,
        TestParsedBody {
            value: "ok".to_string()
        }
    );
}

#[test]
fn test_parse_tracker_response_maps_unauthorized_to_authentication_failed_naming_both_args() {
    let response = CappedResponse {
        status: reqwest::StatusCode::UNAUTHORIZED,
        body: Vec::new(),
    };

    let result: Result<TestParsedBody, _> =
        parse_tracker_response(response, "test tracker", "widget");

    match result {
        Err(IssueTrackerError::AuthenticationFailed(message)) => {
            assert!(message.contains("test tracker"), "got: {message}");
            assert!(message.contains("widget"), "got: {message}");
        }
        other => panic!("expected AuthenticationFailed, got {other:?}"),
    }
}

#[test]
fn test_parse_tracker_response_maps_forbidden_to_authentication_failed() {
    let response = CappedResponse {
        status: reqwest::StatusCode::FORBIDDEN,
        body: Vec::new(),
    };

    let result: Result<TestParsedBody, _> =
        parse_tracker_response(response, "test tracker", "widget");

    assert!(matches!(
        result,
        Err(IssueTrackerError::AuthenticationFailed(_))
    ));
}

#[test]
fn test_parse_tracker_response_maps_other_non_success_to_request_failed_naming_both_args() {
    let response = CappedResponse {
        status: reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        body: Vec::new(),
    };

    let result: Result<TestParsedBody, _> =
        parse_tracker_response(response, "test tracker", "widget");

    match result {
        Err(IssueTrackerError::RequestFailed(message)) => {
            assert!(message.contains("test tracker"), "got: {message}");
            assert!(message.contains("widget"), "got: {message}");
        }
        other => panic!("expected RequestFailed, got {other:?}"),
    }
}

#[test]
fn test_parse_tracker_response_maps_malformed_json_body_to_request_failed() {
    let response = CappedResponse {
        status: reqwest::StatusCode::OK,
        body: b"not json".to_vec(),
    };

    let result: Result<TestParsedBody, _> =
        parse_tracker_response(response, "test tracker", "widget");

    assert!(matches!(result, Err(IssueTrackerError::RequestFailed(_))));
}

/// A fresh, guaranteed-unique environment variable name for a single test's
/// token, so concurrently-running tests (the default `cargo test` behaviour)
/// never observe each other's `std::env::set_var`/absence of it — mirrors
/// `jira_tests.rs`'s/`azure_devops_tests.rs`'s own `test_token_env_var`
/// helper.
fn test_auth_token_env_var(suffix: &str) -> String {
    format!("HTTP_TEST_READ_AUTH_TOKEN_{suffix}")
}

#[test]
fn test_read_auth_token_returns_the_live_value_when_set() {
    let env_var = test_auth_token_env_var("SET");
    std::env::set_var(&env_var, "the-secret-value");

    let result = read_auth_token(&env_var, "Test Tracker");

    assert_eq!(result.expect("env var is set"), "the-secret-value");
}

#[test]
fn test_read_auth_token_returns_invalid_configuration_naming_the_profile_label_when_unset() {
    // Deliberately never set — and unique enough that no other test in this
    // crate's suite ever sets it.
    let env_var = test_auth_token_env_var("NEVER_SET");
    std::env::remove_var(&env_var);

    let result = read_auth_token(&env_var, "Test Tracker");

    match result {
        Err(IssueTrackerError::InvalidConfiguration(message)) => {
            assert!(message.contains("Test Tracker"), "got: {message}");
            assert!(message.contains(&env_var), "got: {message}");
        }
        other => panic!("expected InvalidConfiguration, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------
// Tier 3: property-based tests
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Exhaustively (via random sampling across the whole range, not just
    /// its boundary literals) proves every address in `127.0.0.0/8` is
    /// blocked.
    #[test]
    fn test_property_every_address_in_loopback_v4_range_is_blocked(
        b in any::<u8>(), c in any::<u8>(), d in any::<u8>(),
    ) {
        prop_assert!(is_blocked_address(v4(127, b, c, d)));
    }

    /// Same, for `169.254.0.0/16`.
    #[test]
    fn test_property_every_address_in_link_local_v4_range_is_blocked(c in any::<u8>(), d in any::<u8>()) {
        prop_assert!(is_blocked_address(v4(169, 254, c, d)));
    }

    /// Same, for `10.0.0.0/8`.
    #[test]
    fn test_property_every_address_in_private_10_range_is_blocked(
        b in any::<u8>(), c in any::<u8>(), d in any::<u8>(),
    ) {
        prop_assert!(is_blocked_address(v4(10, b, c, d)));
    }

    /// Same, for `172.16.0.0/12` — the second octet is constrained to the
    /// `16..=31` range the `/12` prefix actually covers, rather than any
    /// `172.x.x.x` address.
    #[test]
    fn test_property_every_address_in_private_172_range_is_blocked(
        b in 16u8..=31u8, c in any::<u8>(), d in any::<u8>(),
    ) {
        prop_assert!(is_blocked_address(v4(172, b, c, d)));
    }

    /// Same, for `192.168.0.0/16`.
    #[test]
    fn test_property_every_address_in_private_192_168_range_is_blocked(c in any::<u8>(), d in any::<u8>()) {
        prop_assert!(is_blocked_address(v4(192, 168, c, d)));
    }

    /// Same, for `100.64.0.0/10` (RFC 6598 shared/carrier-grade-NAT address
    /// space, which the Alibaba Cloud metadata address `100.100.100.200`
    /// falls inside of) — the second octet is constrained to the `64..=127`
    /// span a `/10` prefix on `100.64.0.0` actually covers, rather than any
    /// `100.x.x.x` address, with the remaining two octets fully arbitrary.
    #[test]
    fn test_property_every_address_in_cgnat_range_is_blocked(
        b in 64u8..=127u8, c in any::<u8>(), d in any::<u8>(),
    ) {
        prop_assert!(is_blocked_address(v4(100, b, c, d)));
    }

    /// Same, for `fe80::/10` — the first 16-bit segment is constrained to
    /// `0xfe80..=0xfebf`, the exact span a `/10` prefix on `fe80::` covers,
    /// with every other segment fully arbitrary.
    #[test]
    fn test_property_every_address_in_link_local_v6_range_is_blocked(
        first in 0xfe80u16..=0xfebfu16,
        s1 in any::<u16>(), s2 in any::<u16>(), s3 in any::<u16>(),
        s4 in any::<u16>(), s5 in any::<u16>(), s6 in any::<u16>(), s7 in any::<u16>(),
    ) {
        prop_assert!(is_blocked_address(v6([first, s1, s2, s3, s4, s5, s6, s7])));
    }

    /// Same, for `fc00::/7` (`0xfc00..=0xfdff` on the first segment).
    #[test]
    fn test_property_every_address_in_unique_local_v6_range_is_blocked(
        first in 0xfc00u16..=0xfdffu16,
        s1 in any::<u16>(), s2 in any::<u16>(), s3 in any::<u16>(),
        s4 in any::<u16>(), s5 in any::<u16>(), s6 in any::<u16>(), s7 in any::<u16>(),
    ) {
        prop_assert!(is_blocked_address(v6([first, s1, s2, s3, s4, s5, s6, s7])));
    }

    /// A curated, known-safe first-octet set guarantees no overlap with any
    /// blocked IPv4 range regardless of the remaining, randomly generated
    /// octets — unlike a fully unconstrained `any::<u32>()` sample, which
    /// would sometimes coincidentally land inside a blocked range and make
    /// this property false for reasons unrelated to a bug.
    #[test]
    fn test_property_curated_public_v4_addresses_are_never_blocked(
        first in prop::sample::select(vec![1u8, 8, 9, 11, 20, 50, 74, 93, 151, 198, 203]),
        b in any::<u8>(), c in any::<u8>(), d in any::<u8>(),
    ) {
        prop_assert!(!is_blocked_address(v4(first, b, c, d)));
    }

    /// `2000::/3` is the IANA global-unicast allocation and does not
    /// intersect `::1`, `fe80::/10`, or `fc00::/7` for any value of the
    /// remaining, randomly generated segments. `0x2002` (the 6to4 prefix)
    /// and `0x0064` (the first segment of the NAT64 well-known prefix,
    /// `64:ff9b::/96`) are excluded from the sampled first segment: both
    /// values are now unwrapped to their embedded IPv4 address rather than
    /// treated as an opaque native IPv6 address, so this property — which
    /// asserts the *native* address is never blocked regardless of the
    /// remaining segments — would otherwise sometimes fail whenever the
    /// randomly generated remaining segments happen to encode a blocked
    /// IPv4 address, for reasons unrelated to a bug in this property.
    #[test]
    fn test_property_curated_public_v6_addresses_are_never_blocked(
        first in (0x2000u16..=0x3fffu16).prop_filter(
            "excludes the 6to4 (0x2002) and NAT64 (0x0064) embedding prefixes",
            |first| *first != 0x2002 && *first != 0x0064,
        ),
        s1 in any::<u16>(), s2 in any::<u16>(), s3 in any::<u16>(),
        s4 in any::<u16>(), s5 in any::<u16>(), s6 in any::<u16>(), s7 in any::<u16>(),
    ) {
        prop_assert!(!is_blocked_address(v6([first, s1, s2, s3, s4, s5, s6, s7])));
    }

    /// Totality: `is_blocked_address` must never panic for any bit pattern,
    /// blocked or not — a lazy implementation that indexes into a
    /// fixed-size table or otherwise assumes a restricted input domain
    /// would fail this for some generated value.
    #[test]
    fn test_property_is_blocked_address_never_panics(raw4 in any::<u32>(), raw6 in any::<u128>()) {
        let _ = is_blocked_address(IpAddr::V4(Ipv4Addr::from(raw4)));
        let _ = is_blocked_address(IpAddr::V6(Ipv6Addr::from(raw6)));
    }

    /// Ties `is_blocked_address` to `HardenedResolver` generatively: for any
    /// address `is_blocked_address` reports as blocked, wrapping a
    /// single-address `FakeResolver` returning exactly that address must
    /// cause `HardenedResolver::resolve` to fail. This guards against the
    /// two implementations drifting out of sync — e.g. `HardenedResolver`
    /// using its own hand-rolled duplicate of the range checks instead of
    /// actually calling `is_blocked_address` — across arbitrary input, not
    /// just the handful of literals exercised by the Tier 1/2 tests above.
    #[test]
    fn test_property_hardened_resolver_agrees_with_is_blocked_address_for_loopback_v4(
        b in any::<u8>(), c in any::<u8>(), d in any::<u8>(),
    ) {
        let addr = v4(127, b, c, d);
        prop_assert!(is_blocked_address(addr));

        let resolver = HardenedResolver::with_inner(FakeResolver::single(SocketAddr::new(addr, 0)));
        let name: reqwest::dns::Name = "agreement.example.test".parse().expect("valid dns name");
        let result = block_on(resolver.resolve(name));

        prop_assert!(result.is_err());
    }
}
