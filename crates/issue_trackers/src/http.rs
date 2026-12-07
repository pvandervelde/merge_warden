//! Shared, hardened outbound-HTTP-client infrastructure for every tracker
//! adapter (Task 5.0 of the issue-tracker abstraction, ADR-007 /
//! [issue-tracker.md §6](../../../../docs/spec/interfaces/issue-tracker.md#6-outbound-request-hardening-non-github-adapters)).
//!
//! This module is the **only** sanctioned way any adapter in this crate
//! constructs a `reqwest::Client` or reads a response body for a
//! `base_url`-bearing tracker connection (tasks.md 5.6). It implements, in
//! one place, the five outbound-request-hardening requirements every
//! non-GitHub adapter (`azure_devops`, `jira`, `gitlab`, `linear`) must
//! apply without exception, and the subset (points 2, 4, 5) the `github`
//! adapter applies despite its explicit exemption from points 1 and 3 (its
//! target host is the fixed, compiled-in `api.github.com`, never an
//! operator- or repository-supplied value):
//!
//! 1. **HTTPS-only** — [`build_hardened_client`] unconditionally enables
//!    `reqwest::ClientBuilder::https_only(true)` as defense-in-depth beyond
//!    [`TrackerProfile::validate`]'s config-time string check: even if a
//!    malformed `base_url` ever slipped past that check, the HTTP client
//!    itself refuses to make a plaintext request.
//! 2. **No automatic redirect-following** — every client this module builds
//!    (including [`build_github_exempt_client`]) is constructed with
//!    `redirect::Policy::none()`, unconditionally.
//! 3. **Post-DNS-resolution IP blocking** — [`HardenedResolver`] wraps an
//!    inner `reqwest::dns::Resolve` implementation and filters every
//!    resolved address through [`is_blocked_address`] *after* resolution,
//!    not by inspecting the hostname string. This is the DNS-rebinding-safe
//!    mechanism: a hostname that resolves to a public address at one moment
//!    and a private/loopback/link-local/cloud-metadata address at another is
//!    still blocked whenever the unsafe address is actually the one
//!    returned, because the check runs on every resolution, not once at
//!    config-validation time. [`build_hardened_client`] installs
//!    [`HardenedResolver`] as the client's DNS resolver;
//!    [`build_github_exempt_client`] deliberately does not (§6's exemption).
//! 4. **Per-request timeout** — [`DEFAULT_REQUEST_TIMEOUT`], applied to
//!    every client this module builds.
//! 5. **Response-size cap enforced while streaming** —
//!    [`send_and_read_capped`] reads the response body one chunk at a time
//!    via `reqwest::Response::chunk`, aborting as soon as the accumulated
//!    size exceeds [`MAX_RESPONSE_BODY_BYTES`], rather than buffering the
//!    full body (e.g. via `Response::bytes`) before checking its length.
//! 6. **Defence-in-depth redirect-target re-validation** —
//!    [`revalidate_redirect_target`] re-applies the https-only and
//!    IP-blocking checks to a `Location` header value. This is expected to
//!    be dead code in the normal flow (`redirect::Policy::none()` already
//!    prevents `reqwest` from following any redirect at all), but is
//!    exercised directly by its own tests per tasks.md 5.4's explicit
//!    "spec-anticipated, not speculative" framing.
//!
//! # Chosen DNS-rebinding-safety mechanism
//!
//! `reqwest` does not expose a "give me the resolved `SocketAddr` before
//! connecting" hook on `Client` directly. The mechanism chosen here is a
//! custom `reqwest::dns::Resolve` implementation ([`HardenedResolver`]) that
//! wraps an inner resolver (production code uses [`SystemResolver`], a thin
//! wrapper around `tokio::net::lookup_host` — `reqwest`'s own built-in
//! resolver, `gai::GaiResolver`, is a private implementation detail of the
//! `reqwest` crate and cannot be named or wrapped from outside it), performs
//! the lookup, and filters the resolved addresses through
//! [`is_blocked_address`] before returning them to `reqwest`'s connector —
//! so a blocked address is never even attempted for a TCP connect,
//! regardless of which hostname produced it or when. [`HardenedResolver`] is
//! generic over its inner resolver specifically so this crate's own test
//! suite can inject a deterministic fake resolver instead of performing real
//! DNS lookups (see `http_tests.rs`).

use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use crate::{config::TrackerProfile, IssueTrackerError};

/// Maximum time a single outbound tracker request (connect + send + receive
/// headers + receive body) may take before it is abandoned (§6 point 4).
/// Not currently operator-configurable — one fixed, conservative bound
/// shared by every client this module builds.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum number of response-body bytes [`send_and_read_capped`] will
/// accumulate from a single outbound tracker response before abandoning the
/// request and returning [`IssueTrackerError::RequestFailed`] (§6 point 5).
/// Enforced while streaming the body, never after buffering it in full.
pub const MAX_RESPONSE_BODY_BYTES: u64 = 1024 * 1024;

/// The status code and (capped) body bytes of a completed outbound tracker
/// request, as read by [`send_and_read_capped`]. Deliberately carries no
/// tracker-specific interpretation (e.g. "is this an auth failure") — that
/// mapping is each adapter's own responsibility (Task 9), since different
/// trackers signal authentication failure with different status codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CappedResponse {
    /// The HTTP status code the tracker responded with.
    pub status: reqwest::StatusCode,
    /// The complete response body. Never truncated: this field is only ever
    /// populated when the body's total size did not exceed
    /// [`MAX_RESPONSE_BODY_BYTES`]; an oversized body produces
    /// [`IssueTrackerError::RequestFailed`] instead of a partially-filled
    /// value here. The check runs after each chunk is appended (not before),
    /// so the *peak* buffer size while streaming can briefly exceed the cap
    /// by up to one chunk's length — see
    /// [`send_and_read_capped_with_limit`]'s loop — but the final value
    /// stored here never does.
    pub body: Vec<u8>,
}

/// Returns `true` iff `addr` falls inside one of the loopback, link-local,
/// private, unspecified, broadcast, multicast, carrier-grade-NAT, or
/// cloud-metadata ranges §6 point 3 requires every non-GitHub adapter to
/// block, checked against an address obtained *after* DNS resolution (never
/// a hostname string):
///
/// - IPv4: `127.0.0.0/8` (loopback), `169.254.0.0/16` (link-local; covers the
///   `169.254.169.254` cloud-metadata address), `10.0.0.0/8`,
///   `172.16.0.0/12`, `192.168.0.0/16` (private-use), `0.0.0.0/8`
///   (unspecified — the whole `/8`, not just the literal `0.0.0.0`, since a
///   `connect()` to any address in this block is often treated by the kernel
///   as loopback), `255.255.255.255` (broadcast), `224.0.0.0/4` (multicast),
///   and `100.64.0.0/10` (RFC 6598 shared/carrier-grade-NAT space, which
///   covers the Alibaba Cloud metadata address `100.100.100.200`).
/// - IPv6: `::1` (loopback), `fe80::/10` (link-local), `fc00::/7`
///   (unique local), `::` (unspecified), `ff00::/8` (multicast).
/// - Legacy IPv4-in-IPv6 embeddings are unwrapped and the carried IPv4
///   address checked against the same IPv4 ranges above (minus the
///   `0.0.0.0/8` unspecified rule — see [`is_blocked_ipv4_embedded`]):
///   IPv4-mapped (`::ffff:a.b.c.d`), deprecated IPv4-compatible
///   (`::a.b.c.d`), 6to4 (`2002::/16`), and the NAT64 well-known prefix
///   (`64:ff9b::/96`).
///
/// This function is pure and synchronous specifically so it can be unit- and
/// property-tested directly against every range boundary without needing a
/// real network call or DNS lookup for any case; [`HardenedResolver`] is the
/// only production call site.
pub fn is_blocked_address(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => {
            // `::ffff:a.b.c.d` — not in the literal §6 point-3 range list,
            // but a well-known bypass technique for an IP-range check that
            // only inspects the "native" address family: unwrap to the
            // carried IPv4 address and apply the same IPv4 ranges to it.
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ipv4_embedded(mapped);
            }
            if is_blocked_ipv6(v6) {
                return true;
            }
            if let Some(embedded) = embedded_ipv4_from_legacy_encoding(v6) {
                return is_blocked_ipv4_embedded(embedded);
            }
            false
        }
    }
}

/// Extracts the carried IPv4 address from the two legacy IPv4-in-IPv6
/// embedding schemes [`is_blocked_address`] unwraps beyond IPv4-mapped
/// (already handled via `to_ipv4_mapped` before this function is ever
/// called): deprecated IPv4-compatible (`::a.b.c.d`, first 96 bits zero, no
/// `ffff` marker segment) and 6to4 (`2002::/16`, embedding the address in the
/// 32 bits immediately following the `2002:` prefix). Returns `None` when
/// `addr` matches neither scheme.
fn embedded_ipv4_from_legacy_encoding(addr: Ipv6Addr) -> Option<Ipv4Addr> {
    let segments = addr.segments();
    if segments[0..6] == [0, 0, 0, 0, 0, 0] {
        return Some(ipv4_from_segments(segments[6], segments[7]));
    }
    if segments[0] == 0x2002 {
        return Some(ipv4_from_segments(segments[1], segments[2]));
    }
    if segments[0..6] == [0x0064, 0xff9b, 0, 0, 0, 0] {
        return Some(ipv4_from_segments(segments[6], segments[7]));
    }
    None
}

/// Builds an [`Ipv4Addr`] from two 16-bit segments carrying its 32 bits, as
/// found embedded in an IPv6 address under one of the legacy encoding
/// schemes [`embedded_ipv4_from_legacy_encoding`] recognises.
fn ipv4_from_segments(high: u16, low: u16) -> Ipv4Addr {
    Ipv4Addr::new(
        (high >> 8) as u8,
        (high & 0xff) as u8,
        (low >> 8) as u8,
        (low & 0xff) as u8,
    )
}

/// `is_blocked_address`'s IPv4 half for a genuinely native IPv4 input (never
/// an address recovered from unwrapping an IPv6 embedding — see
/// [`is_blocked_ipv4_embedded`] for that narrower case): every check
/// [`is_blocked_ipv4_embedded`] performs, plus the `0.0.0.0/8` unspecified
/// rule (the *whole* `/8`, not only the literal `0.0.0.0` std's own
/// `is_unspecified` checks for — on Linux, `connect()` to any address in this
/// block is often treated by the kernel as loopback, a well-documented
/// SSRF-filter-bypass).
fn is_blocked_ipv4(addr: Ipv4Addr) -> bool {
    addr.octets()[0] == 0 || is_blocked_ipv4_embedded(addr)
}

/// The narrower IPv4-range check applied to an address recovered by
/// unwrapping a legacy IPv4-in-IPv6 embedding (IPv4-mapped, deprecated
/// IPv4-compatible, 6to4, or NAT64) — every check [`is_blocked_ipv4`]
/// performs *except* the `0.0.0.0/8` whole-`/8` unspecified rule. That rule
/// is deliberately omitted here: an embedded `0.0.0.2`-style address (e.g.
/// the deprecated-IPv4-compatible form of a native IPv6 address adjacent to
/// `::1`) is not itself a native `0.x.x.x` input and must not be blocked via
/// this path, since `Ipv6Addr::UNSPECIFIED` (`::`) and the true `::1`
/// loopback are already covered directly by [`is_blocked_ipv6`] before this
/// function is ever reached. Delegates to `std::net::Ipv4Addr`'s own
/// `is_loopback`/`is_link_local`/`is_private`/`is_broadcast`/`is_multicast`
/// predicates rather than re-deriving the exact same octet-range arithmetic
/// by hand, so this function cannot silently drift from the standard
/// library's own, well-tested definition of each range.
fn is_blocked_ipv4_embedded(addr: Ipv4Addr) -> bool {
    addr.is_loopback()
        || addr.is_link_local()
        || addr.is_private()
        || addr.is_broadcast()
        || addr.is_multicast()
        || is_cgnat_ipv4(addr)
}

/// Returns `true` iff `addr` falls inside `100.64.0.0/10` (RFC 6598
/// shared/carrier-grade-NAT address space) — not in the literal §6 point-3
/// range list, but the Alibaba Cloud instance-metadata endpoint
/// (`100.100.100.200`) falls inside it, directly analogous to the
/// already-blocked `169.254.169.254` AWS/Azure/GCP metadata address, just for
/// a different cloud provider.
fn is_cgnat_ipv4(addr: Ipv4Addr) -> bool {
    let octets = addr.octets();
    octets[0] == 100 && (64..=127).contains(&octets[1])
}

/// `is_blocked_address`'s IPv6 half: loopback (`::1`), link-local
/// (`fe80::/10`), unique-local (`fc00::/7`), unspecified (`::`), and
/// multicast (`ff00::/8`). The link-local and unique-local ranges are
/// checked directly against the first 16-bit segment's numeric range
/// (rather than via a `to_ipv4_mapped`-style std helper, since std does not
/// expose an `is_unique_local`/`is_unicast_link_local` pair with exactly
/// these semantics on stable `Ipv6Addr` in every targeted toolchain) — the
/// ranges are each expressed as an inclusive bound on `segments()[0]` alone,
/// matching the property tests, which likewise constrain only the first
/// segment and leave the remaining seven fully arbitrary. Unspecified and
/// multicast delegate to `std::net::Ipv6Addr`'s own
/// `is_unspecified`/`is_multicast` predicates.
fn is_blocked_ipv6(addr: Ipv6Addr) -> bool {
    if addr == Ipv6Addr::LOCALHOST || addr.is_unspecified() || addr.is_multicast() {
        return true;
    }
    let first = addr.segments()[0];
    (0xfe80..=0xfebf).contains(&first) || (0xfc00..=0xfdff).contains(&first)
}

/// The default inner resolver [`HardenedResolver::new`] wraps in production:
/// performs ordinary OS-level DNS resolution via `tokio::net::lookup_host`.
///
/// `reqwest`'s own built-in resolver (`gai::GaiResolver`) is a private
/// implementation detail of the `reqwest` crate — it cannot be named or
/// wrapped from outside it — so this crate provides its own minimal
/// equivalent instead, used only as [`HardenedResolver`]'s default inner
/// resolver.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemResolver;

impl reqwest::dns::Resolve for SystemResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            // The port passed here is irrelevant: `reqwest::dns::Resolve`'s
            // own documentation states any explicit port in the request URL
            // overrides whatever port the resolved `SocketAddr`s carry.
            // Passing an owned `(String, u16)` (rather than `(&str, u16)`)
            // keeps the resolved iterator's type fully `'static`-owned, with
            // no lifetime tied back to this function's local `host` binding.
            let addrs = tokio::net::lookup_host((host, 0)).await?;
            Ok(Box::new(addrs) as reqwest::dns::Addrs)
        })
    }
}

/// A `reqwest::dns::Resolve` implementation that performs ordinary DNS
/// resolution via an inner resolver (`R`), then is intended to filter every
/// resolved address through [`is_blocked_address`] before `reqwest`'s
/// connector ever attempts a TCP connection to it — the DNS-rebinding-safe
/// mechanism required by §6 point 3 (see the module-level documentation for
/// why a custom resolver, rather than a hostname-string check, is
/// necessary).
///
/// Generic over its inner resolver so production code
/// ([`HardenedResolver::new`]) wraps [`SystemResolver`], while this crate's
/// test suite can wrap a deterministic fake resolver instead
/// ([`HardenedResolver::with_inner`]), making the DNS-rebinding tests fully
/// deterministic and independent of real DNS infrastructure.
#[derive(Clone)]
pub struct HardenedResolver<R = SystemResolver> {
    /// The resolver consulted for the underlying lookup before filtering.
    inner: R,
}

impl HardenedResolver<SystemResolver> {
    /// Builds a [`HardenedResolver`] wrapping [`SystemResolver`] — the
    /// production constructor.
    pub fn new() -> Self {
        Self {
            inner: SystemResolver,
        }
    }
}

impl Default for HardenedResolver<SystemResolver> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R> HardenedResolver<R> {
    /// Builds a [`HardenedResolver`] wrapping an arbitrary inner resolver.
    /// [`build_github_exempt_client`]'s non-blocking path does not use this
    /// constructor at all (that path skips [`HardenedResolver`] entirely, per
    /// §6's GitHub exemption from point 3) — this constructor exists
    /// primarily so this crate's own tests can inject a deterministic fake
    /// resolver (see `http_tests.rs`).
    pub fn with_inner(inner: R) -> Self {
        Self { inner }
    }
}

/// The error [`HardenedResolver::resolve`] produces when every address its
/// inner resolver returned for a given name was blocked by
/// [`is_blocked_address`] — surfaced to `reqwest` as a resolution failure
/// (never a panic, never a silent empty-but-successful resolution).
#[derive(Debug)]
struct AllResolvedAddressesBlockedError;

impl fmt::Display for AllResolvedAddressesBlockedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("every DNS-resolved address for this host is blocked (loopback/link-local/private/cloud-metadata)")
    }
}

impl std::error::Error for AllResolvedAddressesBlockedError {}

impl<R> reqwest::dns::Resolve for HardenedResolver<R>
where
    R: reqwest::dns::Resolve + Clone + 'static,
{
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let inner = self.inner.clone();
        Box::pin(async move {
            // Re-runs on every single call (no caching of a prior
            // resolution's verdict) — this is the actual DNS-rebinding
            // defense: the same hostname can resolve differently on
            // different calls, and every resolution must be checked afresh.
            let addrs = inner.resolve(name).await?;
            let filtered: Vec<SocketAddr> = addrs
                .filter(|addr| !is_blocked_address(addr.ip()))
                .collect();
            if filtered.is_empty() {
                let err: Box<dyn std::error::Error + Send + Sync> =
                    Box::new(AllResolvedAddressesBlockedError);
                return Err(err);
            }
            Ok(Box::new(filtered.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Parses `base_url` and, if its host is an IP literal (as opposed to a
/// hostname), rejects it when [`is_blocked_address`] considers that address
/// blocked. An IP-literal host is never passed through [`HardenedResolver`]
/// — there is no DNS lookup to intercept for it — so without this check a
/// `base_url` such as `https://169.254.169.254` would bypass §6 point 3
/// entirely: the string would pass [`TrackerProfile::validate`]'s
/// `https://`-prefix check, and [`HardenedResolver`] would never run because
/// `reqwest` connects to an IP-literal host directly, with no resolution
/// step to intercept.
///
/// Ordinary hostnames are deliberately left unchecked here: whether *they*
/// resolve to a blocked address is [`HardenedResolver`]'s job, re-verified
/// on every connection attempt (the DNS-rebinding-safe property) rather than
/// once at config-validation time against a single snapshot resolution.
///
/// Called from [`TrackerProfile::validate`] and, transitively, from
/// [`build_hardened_client`] (which calls `validate` before constructing the
/// client) — so there is exactly one implementation of this check, not two
/// independently-maintained copies that could drift apart.
pub(crate) fn reject_blocked_ip_literal_host(base_url: &str) -> Result<(), IssueTrackerError> {
    let url = url::Url::parse(base_url).map_err(|err| {
        IssueTrackerError::InvalidConfiguration(format!(
            "tracker profile base_url is not a valid URL: {base_url:?} ({err})"
        ))
    })?;
    let blocked = match url.host() {
        Some(url::Host::Ipv4(ip)) => is_blocked_address(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_blocked_address(IpAddr::V6(ip)),
        Some(url::Host::Domain(_)) | None => false,
    };
    if blocked {
        return Err(IssueTrackerError::InvalidConfiguration(format!(
            "tracker profile base_url resolves to a blocked IP-literal host: {base_url:?}"
        )));
    }
    Ok(())
}

/// Builds the hardened `reqwest::Client` every non-GitHub adapter
/// (`azure_devops`, `jira`, `gitlab`, `linear`) must use for outbound
/// requests against `profile`'s connection (§6, full checklist, no
/// exemptions).
///
/// Re-runs [`TrackerProfile::validate`]'s HTTPS-only string check before
/// constructing the client (surfacing the same
/// [`IssueTrackerError::InvalidConfiguration`] Task 4 already defines for a
/// malformed `base_url`), then additionally enables
/// `reqwest::ClientBuilder::https_only(true)` on the client itself — the §6
/// point 1 defense-in-depth layer beyond the config-time string check — and
/// installs [`HardenedResolver`] as the client's DNS resolver (§6 point 3).
pub fn build_hardened_client(
    profile: &TrackerProfile,
) -> Result<reqwest::Client, IssueTrackerError> {
    profile.validate()?;
    let resolver: Arc<dyn reqwest::dns::Resolve> = Arc::new(HardenedResolver::new());
    build_client_with_hardening(Some(resolver), true, DEFAULT_REQUEST_TIMEOUT)
}

/// Builds the hardened `reqwest::Client` the `github` adapter uses (§6's
/// explicit exemption from points 1 and 3): no `https_only` enforcement and
/// no [`HardenedResolver`] IP-blocking, because the GitHub adapter's target
/// host is the fixed, compiled-in `api.github.com`, never an operator- or
/// repository-supplied value. Still redirect-disabled and timeout-bounded
/// (points 2 and 4 apply unconditionally to every adapter, `github`
/// included).
pub fn build_github_exempt_client() -> Result<reqwest::Client, IssueTrackerError> {
    build_client_with_hardening(None, false, DEFAULT_REQUEST_TIMEOUT)
}

/// Shared client-construction mechanics behind both [`build_hardened_client`]
/// and [`build_github_exempt_client`] — the single place `redirect::Policy`,
/// the per-request timeout, `https_only`, and the (optional) DNS resolver
/// override are actually wired into a `reqwest::ClientBuilder`. `resolver`
/// is `None` for [`build_github_exempt_client`] (§6 point 3's exemption —
/// `reqwest`'s own built-in resolver is used, untouched) and
/// `Some(Arc::new(HardenedResolver::new()))` for [`build_hardened_client`].
///
/// `pub(crate)` (rather than a private free function) only so this crate's
/// own test suite (`http_tests.rs`, included as a submodule of this file)
/// can call it directly with a deterministic fake resolver and a relaxed
/// `https_only` flag, to exercise redirect/timeout/response-cap/
/// resolver-wiring behaviour against a local plaintext test double without
/// needing a TLS-terminated server — the two public functions above are the
/// only construction path available to an adapter outside this module.
///
/// # Deliberately does not call `ClientBuilder::no_proxy`
///
/// `reqwest`'s default behaviour of honouring `HTTP_PROXY`/`HTTPS_PROXY`/
/// `NO_PROXY` environment variables is left in place. §6's threat model is an
/// attacker-controlled `base_url` or DNS response reaching an address the
/// *operator* did not intend (SSRF-style); it does not include an attacker
/// who can set this process's environment variables, since that is already
/// host compromise with far broader consequences than this module could
/// mitigate. An operator legitimately running behind a corporate egress
/// proxy needs these variables honoured to reach any tracker at all, so
/// disabling them unconditionally would break real deployments for no
/// corresponding defense-in-depth benefit. (Reviewed in response to
/// automated PR review of #384; accepted as-is rather than changed.)
pub(crate) fn build_client_with_hardening(
    resolver: Option<Arc<dyn reqwest::dns::Resolve>>,
    https_only: bool,
    timeout: Duration,
) -> Result<reqwest::Client, IssueTrackerError> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .https_only(https_only);
    if let Some(resolver) = resolver {
        builder = builder.dns_resolver(resolver);
    }
    builder.build().map_err(|err| {
        IssueTrackerError::InvalidConfiguration(format!(
            "failed to construct hardened HTTP client: {err}"
        ))
    })
}

/// Builds `base_url` with `segments` appended as percent-encoded path
/// segments, via `reqwest::Url`'s `.path_segments_mut()` — the shared
/// mechanism every `base_url`-bearing adapter in this crate uses to build a
/// `{base_url}/{segments joined by '/'}`-shaped request URL from path
/// components that may contain characters (e.g. a space in an Azure DevOps
/// work-item-type name) which must not reach the wire literally. Introduced
/// in Task 9.1 alongside the `azure_devops` adapter, the first consumer; any
/// future adapter building a path-segment-shaped URL from its own `base_url`
/// should call this rather than re-deriving the same `Url::parse` +
/// `path_segments_mut` dance.
///
/// Deliberately does not append any query parameters — a tracker-specific
/// concern (e.g. Azure DevOps's fixed `api-version` parameter) each caller
/// layers on top of the `reqwest::Url` this function returns, since not
/// every tracker's request shape needs one.
pub fn build_url_with_path_segments(
    base_url: &str,
    segments: &[&str],
) -> Result<reqwest::Url, IssueTrackerError> {
    let mut url = reqwest::Url::parse(base_url).map_err(|err| {
        IssueTrackerError::InvalidConfiguration(format!(
            "base_url {base_url:?} is not a valid URL: {err}"
        ))
    })?;
    {
        let mut path_segments = url.path_segments_mut().map_err(|()| {
            IssueTrackerError::InvalidConfiguration(format!(
                "base_url {base_url:?} cannot be used as a base for a relative path"
            ))
        })?;
        for segment in segments {
            path_segments.push(segment);
        }
    }
    Ok(url)
}

/// Executes `request`, reading its response body under
/// [`MAX_RESPONSE_BODY_BYTES`] (§6 point 5). The only sanctioned way an
/// adapter in this crate consumes a tracker response body — calling
/// `reqwest::Response::bytes`/`text` directly bypasses the cap.
pub async fn send_and_read_capped(
    request: reqwest::RequestBuilder,
) -> Result<CappedResponse, IssueTrackerError> {
    send_and_read_capped_with_limit(request, MAX_RESPONSE_BODY_BYTES).await
}

/// [`send_and_read_capped`] parameterised by an explicit byte limit instead
/// of the fixed [`MAX_RESPONSE_BODY_BYTES`] constant. `pub(crate)` so this
/// crate's own tests can exercise the streaming-cap behaviour against a
/// local test double with a small limit (fast, deterministic tests) without
/// needing to actually transfer a multi-megabyte body; [`send_and_read_capped`]
/// is the only limit every real adapter call site uses.
pub(crate) async fn send_and_read_capped_with_limit(
    request: reqwest::RequestBuilder,
    limit: u64,
) -> Result<CappedResponse, IssueTrackerError> {
    let mut response = request
        .send()
        .await
        .map_err(|err| IssueTrackerError::RequestFailed(err.to_string()))?;
    let status = response.status();
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| IssueTrackerError::RequestFailed(err.to_string()))?
    {
        body.extend_from_slice(&chunk);
        if body.len() as u64 > limit {
            return Err(IssueTrackerError::RequestFailed(format!(
                "response body exceeded the {limit}-byte cap"
            )));
        }
    }
    Ok(CappedResponse { status, body })
}

/// Defence-in-depth redirect-target re-validation (§6 point 6 / tasks.md
/// 5.4): re-applies the https-only and post-DNS-resolution IP-blocking
/// checks to a redirect `Location` header value, `location`, using
/// `resolver` to perform the lookup.
///
/// This is expected to be dead code in the normal request flow — every
/// client [`build_hardened_client`]/[`build_github_exempt_client`] produce
/// is built with `redirect::Policy::none()`, so `reqwest` never follows a
/// redirect for this crate to begin with — but is exercised directly by its
/// own tests regardless, per tasks.md 5.4's explicit framing of this path as
/// "spec-anticipated," not speculative: the single unlikely case this guards
/// is a future `reqwest` version, intermediary proxy, or misconfiguration
/// that causes a redirect to be followed despite the policy.
///
/// Rejects as soon as *any* resolved address is blocked, not only when
/// *every* resolved address is — a `resolver` that is not itself a
/// [`HardenedResolver`] (this function is generic over `R: Resolve` and does
/// not require one) would otherwise hand back a mixed public/private
/// address list unfiltered, and accepting that list because at least one
/// address looked public would leave open exactly the DNS-rebinding/
/// multi-answer shape this function exists to guard against. (Tightened in
/// response to automated PR review of #384.)
pub async fn revalidate_redirect_target<R>(
    location: &str,
    resolver: &R,
) -> Result<(), IssueTrackerError>
where
    R: reqwest::dns::Resolve,
{
    let url = reqwest::Url::parse(location).map_err(|err| {
        IssueTrackerError::InvalidConfiguration(format!(
            "redirect target {location:?} is not a valid URL: {err}"
        ))
    })?;

    if url.scheme() != "https" {
        return Err(IssueTrackerError::RequestFailed(format!(
            "redirect target {location:?} must use https, got scheme {:?}",
            url.scheme()
        )));
    }

    let host = url.host_str().ok_or_else(|| {
        IssueTrackerError::InvalidConfiguration(format!("redirect target {location:?} has no host"))
    })?;

    let name: reqwest::dns::Name = host.parse().map_err(|_| {
        IssueTrackerError::InvalidConfiguration(format!(
            "redirect target host {host:?} is not a valid DNS name"
        ))
    })?;

    let addrs: Vec<SocketAddr> = resolver
        .resolve(name)
        .await
        .map_err(|err| {
            IssueTrackerError::RequestFailed(format!(
                "failed to resolve redirect target host {host:?}: {err}"
            ))
        })?
        .collect();

    if addrs.iter().any(|addr| is_blocked_address(addr.ip())) {
        return Err(IssueTrackerError::RequestFailed(format!(
            "redirect target host {host:?} resolved to at least one blocked (loopback/link-local/\
             private/cloud-metadata) address"
        )));
    }

    Ok(())
}

/// Returns `true` iff `status` is a tracker's signal that the presented
/// credential was rejected (expired/invalid token/PAT, insufficient scope) —
/// shared by every non-GitHub adapter's response-handling tail, alongside
/// [`parse_tracker_response`].
///
/// Extracted (Task 9.2 Refactor pass) from `azure_devops.rs`'s
/// module-private copy once `jira.rs` (Task 9.2) confirmed the identical
/// 401-or-403 predicate applies verbatim to a second tracker — see
/// `docs/catalog.md` and `.llm/findings/multiple-issue-trackers.md`'s Task
/// 9.2 Refactor entry for the before/after.
pub fn is_authentication_failure(status: reqwest::StatusCode) -> bool {
    status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN
}

/// Shared tail of every non-GitHub adapter's `resolve` response handling,
/// for a response whose 404 semantics (if any) have *already* been decided
/// by the caller before this function is ever reached — 404 is the one axis
/// that genuinely differs per adapter/call (e.g. Azure DevOps's work-item
/// call maps 404 to [`WorkItemResolution::NotFound`][crate::WorkItemResolution::NotFound],
/// while its second, work-item-type call deliberately does not, since the
/// work item itself was already found by the first call; Jira's single call
/// maps 404 to `NotFound` directly) — so this function takes no 404 opinion
/// at all and must only ever be called once the caller's own 404 branch has
/// already returned.
///
/// Checks `response.status` for an authentication failure (401/403 →
/// [`IssueTrackerError::AuthenticationFailed`]) or any other non-2xx (→
/// [`IssueTrackerError::RequestFailed`]), then deserializes `response.body`
/// as `T` (parse failure → `RequestFailed` as well). `tracker_name` (e.g.
/// `"azure devops"`/`"jira"`) and `request_name` (e.g.
/// `"work-item"`/`"work-item-type"`/`"issue"`) are both interpolated into
/// every error message, so a caller issuing more than one outbound call per
/// `resolve` (Azure DevOps) can still tell which call failed from the
/// message alone.
///
/// Extracted (Task 9.2 Refactor pass) from `azure_devops.rs`'s
/// module-private `parse_tracker_response` (originally added in the Task 9.1
/// Refactor pass to remove a within-file duplication between that adapter's
/// two sequential calls) into this shared location once `jira.rs`'s
/// equivalent inline logic (Task 9.2) confirmed the exact same shape, modulo
/// only the `tracker_name`/`request_name` string literals — see
/// `docs/catalog.md` and `.llm/findings/multiple-issue-trackers.md`'s Task
/// 9.2 Refactor entry. Deliberately does *not* take over the 404 decision
/// itself (see above) — forcing every adapter through a single
/// 404-interpretation callback was considered and rejected as an awkward fit
/// for Azure DevOps's genuinely two-call, disagreeing-404-semantics shape.
pub fn parse_tracker_response<T: serde::de::DeserializeOwned>(
    response: CappedResponse,
    tracker_name: &str,
    request_name: &str,
) -> Result<T, IssueTrackerError> {
    if is_authentication_failure(response.status) {
        return Err(IssueTrackerError::AuthenticationFailed(format!(
            "{tracker_name} rejected the credential for the {request_name} request (status {})",
            response.status
        )));
    }
    if !response.status.is_success() {
        return Err(IssueTrackerError::RequestFailed(format!(
            "{tracker_name} {request_name} request failed with status {}",
            response.status
        )));
    }
    serde_json::from_slice(&response.body).map_err(|err| {
        IssueTrackerError::RequestFailed(format!(
            "failed to parse {tracker_name} {request_name} response: {err}"
        ))
    })
}

/// Reads the environment variable named `auth_token_env` fresh — never
/// cached, never logged, never embedded in any error message — returning
/// [`IssueTrackerError::InvalidConfiguration`] naming `profile_label` (e.g.
/// `"Azure DevOps"`/`"Jira"`) if it is unset. No network call is ever
/// attempted before this check.
///
/// Every non-GitHub adapter's struct holds only the environment-variable
/// *name* on `self` (never the secret value); this is the single place that
/// name is actually resolved to the live secret, at `resolve`-call time,
/// immediately before the result is handed to `reqwest`'s own
/// `basic_auth`/`bearer_auth` (which this crate never constructs by hand).
///
/// Extracted (Task 9.2 Refactor pass) once `jira.rs` (Task 9.2) confirmed
/// the identical read-fresh-and-map-to-`InvalidConfiguration` pattern first
/// established by `azure_devops.rs` (Task 9.1) — a single call site provided
/// no duplication-removal benefit at the time of the Task 9.1 Refactor pass;
/// a second call site does. See `docs/catalog.md` and
/// `.llm/findings/multiple-issue-trackers.md`'s Task 9.2 Refactor entry.
pub fn read_auth_token(
    auth_token_env: &str,
    profile_label: &str,
) -> Result<String, IssueTrackerError> {
    std::env::var(auth_token_env).map_err(|_| {
        IssueTrackerError::InvalidConfiguration(format!(
            "environment variable {auth_token_env:?} (this {profile_label} profile's auth_token_env) is not set"
        ))
    })
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
