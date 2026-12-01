//! Strict CORS/Origin validation, `/api/health` Host sanitization, loopback bind policy,
//! render duration bounds, and SSRF + DNS-rebinding protection for `tona-server` (`ML.89`).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs as _};

/// Default loopback bind address for `tona-server`.
pub const DEFAULT_SERVER_BIND_HOST: &str = "127.0.0.1";

/// Maximum render duration accepted by HTTP server offline render endpoints (`120.0` seconds).
pub const MAX_SERVER_RENDER_DURATION_SECS: f64 = 120.0;

/// Default render duration (seconds) when omitted on `POST /api/vibe/render`.
pub const DEFAULT_SERVER_RENDER_DURATION_SECS: f64 = 4.0;

/// HTTP 403 Forbidden status code.
pub const STATUS_FORBIDDEN: u16 = 403;

/// Standard HTTP `Origin` request header name.
pub const HEADER_ORIGIN: &str = "Origin";

/// Standard HTTP `Host` request header name.
pub const HEADER_HOST: &str = "Host";

/// Environment variable supplying comma-separated allowed CORS origins for `tona-server`.
pub const ENV_TONA_SERVER_CORS_ORIGINS: &str = "TONA_SERVER_CORS_ORIGINS";

const DEFAULT_HTTP_PORT: u16 = 80;
const DEFAULT_HTTPS_PORT: u16 = 443;
const MAX_DNS_HOSTNAME_LEN: usize = 253;
const MAX_DNS_LABEL_LEN: usize = 63;

const BLOCKED_METADATA_HOSTS: &[&str] = &[
    "metadata.google.internal",
    "metadata",
    "metadata.goog",
    "instance-data",
    "metadata.azure.internal",
    "alibaba-inc.com",
];
const INTERNAL_DNS_SUFFIX: &str = ".internal";
const LOCAL_DNS_SUFFIXES: &[&str] = &[".localhost", ".local"];
#[cfg(unix)]
const PROC_KERNEL_HOSTNAME_PATH: &str = "/proc/sys/kernel/hostname";
#[cfg(unix)]
const ETC_HOSTNAME_PATH: &str = "/etc/hostname";
#[cfg(unix)]
const ETC_HOSTS_PATH: &str = "/etc/hosts";
#[cfg(not(target_arch = "wasm32"))]
const ENV_OS_HOSTNAME: &str = "HOSTNAME";

/// Parsed `(scheme, canonical_host, effective_port, explicit_port)` tuple for origin/endpoint comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedHttpOrigin {
    scheme: &'static str,
    host_lower: String,
    effective_port: u16,
    explicit_port: Option<u16>,
}

/// Outcome of validating an HTTP or WebSocket `Origin` header against server policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginPolicyOutcome {
    /// Request carried no `Origin` header (non-browser CLI/SDK/native caller).
    NoOrigin,
    /// Request `Origin` matched same-origin server authority or an explicit `--cors-origin` entry.
    Allowed(String),
    /// Request carried a disallowed, malformed, wildcard, or `null` `Origin`.
    Denied,
}

/// Returns `true` when `host` designates a local loopback interface (`127.0.0.0/8`, `::1`, `localhost`).
#[must_use]
pub fn is_loopback_bind_host(host: &str) -> bool {
    let trimmed = host.trim();
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    if unbracketed
        .trim_end_matches('.')
        .eq_ignore_ascii_case("localhost")
    {
        return true;
    }
    unbracketed
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Returns `true` when the request origin is trustworthy for `COOP` / `COEP` headers (`M41.13`).
///
/// Accepts `X-Forwarded-Proto: https` (first hop) or loopback `Host` (`"localhost"`, `"127.0.0.1"`,
/// `"[::1]"`, `"::1"`). Plain-HTTP requests to non-loopback hostnames or non-loopback IPs return
/// `false` so browsers do not log untrustworthy-origin COOP warnings.
#[must_use]
pub fn is_potentially_trustworthy_coop_origin(
    host_header: Option<&str>,
    forwarded_proto: Option<&str>,
) -> bool {
    const FORWARDED_PROTO_HTTPS: &str = "https";
    if forwarded_proto
        .and_then(|raw| raw.split(',').next())
        .map(str::trim)
        .is_some_and(|proto| proto.eq_ignore_ascii_case(FORWARDED_PROTO_HTTPS))
    {
        return true;
    }
    let Some(raw) = host_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if raw.contains('@')
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains('?')
        || raw.contains('#')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return false;
    }
    if !raw.starts_with('[') && raw.bytes().filter(|&b| b == b':').count() >= 2 {
        return raw.parse::<Ipv6Addr>().is_ok_and(|ip6| ip6.is_loopback());
    }
    let Ok((host, _port)) = parse_authority_host_and_port(raw) else {
        return false;
    };
    if host.trim_end_matches('.').eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Validates a server-side offline render duration in seconds, rejecting non-finite, `<= 0`, or
/// durations exceeding [`MAX_SERVER_RENDER_DURATION_SECS`].
///
/// # Errors
///
/// Returns a descriptive client error message when `duration_secs` is out of bounds.
pub fn validate_server_render_duration_secs(duration_secs: f64) -> Result<f32, String> {
    if !duration_secs.is_finite() {
        return Err(String::from(
            "Invalid render duration: must be a finite number",
        ));
    }
    if duration_secs <= 0.0 {
        return Err(String::from(
            "Invalid render duration: must be strictly greater than 0",
        ));
    }
    if duration_secs > MAX_SERVER_RENDER_DURATION_SECS {
        return Err(format!(
            "Render duration {duration_secs:.2}s exceeds maximum allowed server limit of {MAX_SERVER_RENDER_DURATION_SECS:.0}s"
        ));
    }
    let as_f32 = duration_secs as f32;
    if !as_f32.is_finite() || as_f32 <= 0.0 {
        return Err(String::from("Invalid render duration"));
    }
    Ok(as_f32)
}

fn parse_authority_host_and_port(authority: &str) -> Result<(&str, Option<u16>), &'static str> {
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains('/')
        || authority.contains('\\')
        || authority.contains('?')
        || authority.contains('#')
        || authority
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("missing host or disallowed characters in authority");
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let (v6_host, tail) = rest.split_once(']').ok_or("unclosed IPv6 bracket")?;
        if v6_host.is_empty() {
            return Err("invalid bracketed IPv6 host");
        }
        if let Err(err) = v6_host.parse::<Ipv6Addr>() {
            tracing::debug!("Rejected invalid bracketed IPv6 host '{v6_host}': {err}");
            return Err("invalid bracketed IPv6 host");
        }
        if tail.is_empty() {
            return Ok((v6_host, None));
        }
        let port_str = tail
            .strip_prefix(':')
            .ok_or("unexpected trailing bytes after IPv6 host")?;
        let port = parse_nonzero_port(port_str)?;
        return Ok((v6_host, Some(port)));
    }
    if let Some((host, port_str)) = authority.rsplit_once(':') {
        if host.is_empty() || host.contains(':') {
            return Err("unbracketed IPv6 or empty host");
        }
        let port = parse_nonzero_port(port_str)?;
        return Ok((host, Some(port)));
    }
    Ok((authority, None))
}

fn parse_nonzero_port(port_str: &str) -> Result<u16, &'static str> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid port");
    }
    match port_str.parse::<u16>() {
        Ok(p) if p > 0 => Ok(p),
        Ok(_) => Err("invalid port"),
        Err(err) => {
            tracing::debug!(port = %port_str, error = %err, "Rejected out-of-range port");
            Err("invalid port")
        }
    }
}

fn is_valid_strict_ascii_host(host: &str) -> bool {
    if host
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_ipv4() || ip.is_ipv6())
    {
        return true;
    }
    let trimmed = host.trim_end_matches('.');
    if trimmed.is_empty() || trimmed.len() > MAX_DNS_HOSTNAME_LEN {
        return false;
    }
    trimmed.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= MAX_DNS_LABEL_LEN
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

fn format_host_with_optional_port(host_lower: &str, port: Option<u16>) -> String {
    let bracketed = if host_lower.contains(':') {
        format!("[{host_lower}]")
    } else {
        host_lower.to_string()
    };
    match port {
        Some(p) => format!("{bracketed}:{p}"),
        None => bracketed,
    }
}

fn parse_strict_http_origin(raw: &str) -> Result<ParsedHttpOrigin, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "*"
        || trimmed.eq_ignore_ascii_case("null")
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(format!("Invalid HTTP origin '{trimmed}'"));
    }
    let (scheme, default_port, rest) = if let Some(after) = trimmed.strip_prefix("http://") {
        ("http", DEFAULT_HTTP_PORT, after)
    } else if let Some(after) = trimmed.strip_prefix("https://") {
        ("https", DEFAULT_HTTPS_PORT, after)
    } else {
        return Err(format!(
            "Invalid HTTP origin '{trimmed}' (expected http:// or https://)"
        ));
    };
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    let (host, explicit_port) = parse_authority_host_and_port(authority)
        .map_err(|reason| format!("Invalid HTTP origin '{trimmed}': {reason}"))?;
    if !is_valid_strict_ascii_host(host) {
        return Err(format!("Invalid host in HTTP origin '{trimmed}'"));
    }
    Ok(ParsedHttpOrigin {
        scheme,
        host_lower: host.trim_end_matches('.').to_ascii_lowercase(),
        effective_port: explicit_port.unwrap_or(default_port),
        explicit_port,
    })
}

/// Validates and normalizes an explicit `--cors-origin` / `TONA_SERVER_CORS_ORIGINS` entry.
///
/// Rejects wildcards (`*`), `null`, non-`http(s)` schemes, userinfo, paths, queries, and CR/LF.
///
/// # Errors
///
/// Returns a descriptive error string when `raw` is not a valid strict `http(s)` origin.
pub fn normalize_cors_origin_entry(raw: &str) -> Result<String, String> {
    let parsed = parse_strict_http_origin(raw)?;
    let authority = format_host_with_optional_port(&parsed.host_lower, parsed.explicit_port);
    Ok(format!("{}://{authority}", parsed.scheme))
}

fn origin_matches_bound_server(origin: &ParsedHttpOrigin, bound_addr: Option<SocketAddr>) -> bool {
    let Some(addr) = bound_addr else {
        return false;
    };
    if origin.effective_port != addr.port() {
        return false;
    }
    let ip = addr.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        return matches!(
            origin.host_lower.as_str(),
            "127.0.0.1" | "::1" | "localhost"
        );
    }
    origin
        .host_lower
        .parse::<IpAddr>()
        .is_ok_and(|orig_ip| orig_ip == ip)
}

const fn is_valid_local_hosts_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !is_forbidden_operator_ssrf_ipv4(v4),
        IpAddr::V6(v6) => !is_forbidden_operator_ssrf_ipv6(v6),
    }
}

fn push_verified_local_os_hostname(out: &mut Vec<String>, candidate: &str) {
    let clean = candidate.trim().trim_end_matches('.').to_ascii_lowercase();
    if clean.is_empty() {
        return;
    }
    match clean.parse::<IpAddr>() {
        Ok(_ip) => return,
        Err(err) => {
            tracing::trace!(
                candidate = %clean,
                error = %err,
                "Local OS hostname candidate is a DNS name"
            );
        }
    }
    if !is_valid_strict_ascii_host(&clean)
        || BLOCKED_METADATA_HOSTS.contains(&clean.as_str())
        || clean.ends_with(INTERNAL_DNS_SUFFIX)
    {
        return;
    }
    if !out.contains(&clean) {
        out.push(clean);
    }
}

fn collect_local_os_hostnames_from_sources(
    kernel_or_env_names: &[&str],
    etc_hosts_text: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    for raw_name in kernel_or_env_names {
        push_verified_local_os_hostname(&mut out, raw_name);
    }
    let Some(hosts_text) = etc_hosts_text else {
        return out;
    };
    for line in hosts_text.lines() {
        let uncommented = line.split('#').next().unwrap_or("").trim();
        if uncommented.is_empty() {
            continue;
        }
        let mut tokens = uncommented.split_whitespace();
        let Some(ip_tok) = tokens.next() else {
            continue;
        };
        let ip_ok = match ip_tok.parse::<IpAddr>() {
            Ok(ip) => is_valid_local_hosts_ip(ip),
            Err(err) => {
                tracing::trace!(
                    token = %ip_tok,
                    error = %err,
                    "Skipped unparseable IP column in /etc/hosts"
                );
                false
            }
        };
        if !ip_ok {
            continue;
        }
        for host_tok in tokens {
            push_verified_local_os_hostname(&mut out, host_tok);
        }
    }
    out
}

#[cfg(unix)]
fn read_optional_trimmed_file(path: &str) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => {
            let trimmed = contents.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Err(err) => {
            tracing::debug!(path = %path, error = %err, "Optional OS hostname file unavailable");
            None
        }
    }
}

/// Reads the kernel and static hostname files (`/proc/sys/kernel/hostname`, `/etc/hostname`).
#[cfg(unix)]
fn read_os_hostname_files() -> Vec<String> {
    [PROC_KERNEL_HOSTNAME_PATH, ETC_HOSTNAME_PATH]
        .into_iter()
        .filter_map(read_optional_trimmed_file)
        .collect()
}

/// Non-Unix native targets (Windows) expose the machine name only through the OS hostname call.
#[cfg(all(not(unix), not(target_arch = "wasm32")))]
const fn read_os_hostname_files() -> Vec<String> {
    Vec::new()
}

/// Reads `/etc/hosts` so locally mapped `FQDN`s of this machine are trusted.
#[cfg(unix)]
fn read_os_hosts_file() -> Option<String> {
    match std::fs::read_to_string(ETC_HOSTS_PATH) {
        Ok(text) => Some(text),
        Err(err) => {
            tracing::debug!(
                path = ETC_HOSTS_PATH,
                error = %err,
                "Unable to read /etc/hosts for local OS hostnames"
            );
            None
        }
    }
}

/// Non-Unix native targets (Windows) are trusted by their OS-reported hostname only.
#[cfg(all(not(unix), not(target_arch = "wasm32")))]
const fn read_os_hosts_file() -> Option<String> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn discover_local_os_hostnames() -> &'static [String] {
    static LOCAL_OS_HOSTNAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    LOCAL_OS_HOSTNAMES.get_or_init(|| {
        let mut raw_names = Vec::new();
        #[cfg(feature = "server")]
        match gethostname::gethostname().into_string() {
            Ok(os_name) => raw_names.push(os_name),
            Err(raw_name) => {
                tracing::debug!(
                    hostname = ?raw_name,
                    "OS-reported hostname is not valid Unicode; ignoring"
                );
            }
        }
        raw_names.extend(read_os_hostname_files());
        match std::env::var(ENV_OS_HOSTNAME) {
            Ok(env_name) => {
                let trimmed = env_name.trim();
                if !trimmed.is_empty() {
                    raw_names.push(trimmed.to_string());
                }
            }
            Err(err) => {
                tracing::trace!(env = ENV_OS_HOSTNAME, error = %err, "HOSTNAME env var not set");
            }
        }
        let hosts_text = read_os_hosts_file();
        let refs: Vec<&str> = raw_names.iter().map(String::as_str).collect();
        collect_local_os_hostnames_from_sources(&refs, hosts_text.as_deref())
    })
}

#[cfg(target_arch = "wasm32")]
const fn discover_local_os_hostnames() -> &'static [String] {
    &[]
}

/// Returns `true` when `host_lower` matches one of this machine's local OS hostnames or `FQDN`s.
///
/// Discovered from the OS hostname call (`gethostname` / `GetComputerNameExW`), Unix kernel
/// hostname files, `HOSTNAME`, or valid local `/etc/hosts` mappings.
#[must_use]
pub fn is_local_os_hostname(host_lower: &str) -> bool {
    let normalized = host_lower.trim().trim_end_matches('.').to_ascii_lowercase();
    discover_local_os_hostnames()
        .iter()
        .any(|candidate| candidate == &normalized)
}

fn origin_matches_trusted_host_header(
    origin: &ParsedHttpOrigin,
    host_header: Option<&str>,
    bound_addr: Option<SocketAddr>,
) -> bool {
    let Some(raw_host) = host_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let Ok((h_host, h_port_opt)) = parse_authority_host_and_port(raw_host) else {
        return false;
    };
    if !is_valid_strict_ascii_host(h_host) {
        return false;
    }
    let h_lower = h_host.trim_end_matches('.').to_ascii_lowercase();
    let default_port = if origin.scheme == "https" {
        DEFAULT_HTTPS_PORT
    } else {
        DEFAULT_HTTP_PORT
    };
    let h_eff_port = h_port_opt.unwrap_or(default_port);
    if origin.host_lower != h_lower || origin.effective_port != h_eff_port {
        return false;
    }
    match bound_addr {
        Some(addr) => {
            if h_eff_port != addr.port() {
                return false;
            }
            if addr.ip().is_loopback() {
                matches!(h_lower.as_str(), "127.0.0.1" | "::1" | "localhost")
            } else if addr.ip().is_unspecified() {
                h_lower == "localhost"
                    || h_lower
                        .parse::<IpAddr>()
                        .is_ok_and(|ip| !ip.is_unspecified())
                    || is_local_os_hostname(&h_lower)
            } else {
                h_lower.parse::<IpAddr>() == Ok(addr.ip()) || is_local_os_hostname(&h_lower)
            }
        }
        None => matches!(h_lower.as_str(), "127.0.0.1" | "::1" | "localhost"),
    }
}

/// Evaluates an incoming `Origin` header against same-origin server authority and explicit
/// `allowed_origins` (`--cors-origin`). Never permits wildcard `*` or `null`.
#[must_use]
pub fn evaluate_request_origin(
    origin_header: Option<&str>,
    host_header: Option<&str>,
    bound_addr: Option<SocketAddr>,
    allowed_origins: &[String],
) -> OriginPolicyOutcome {
    let Some(raw_origin) = origin_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return OriginPolicyOutcome::NoOrigin;
    };
    let Ok(parsed) = parse_strict_http_origin(raw_origin) else {
        return OriginPolicyOutcome::Denied;
    };
    let canonical = format!(
        "{}://{}",
        parsed.scheme,
        format_host_with_optional_port(&parsed.host_lower, parsed.explicit_port)
    );
    if origin_matches_bound_server(&parsed, bound_addr)
        || origin_matches_trusted_host_header(&parsed, host_header, bound_addr)
    {
        return OriginPolicyOutcome::Allowed(canonical);
    }
    for entry in allowed_origins {
        match parse_strict_http_origin(entry) {
            Ok(allowed)
                if allowed.scheme == parsed.scheme
                    && allowed.host_lower == parsed.host_lower
                    && allowed.effective_port == parsed.effective_port =>
            {
                return OriginPolicyOutcome::Allowed(canonical);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(origin = %entry, error = %err, "Skipped invalid configured CORS origin entry");
            }
        }
    }
    OriginPolicyOutcome::Denied
}

fn canonical_bound_authority(bound_addr: Option<SocketAddr>) -> String {
    let Some(addr) = bound_addr else {
        return format!("{DEFAULT_SERVER_BIND_HOST}:3000");
    };
    let port = addr.port();
    match addr.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => format!("{DEFAULT_SERVER_BIND_HOST}:{port}"),
        IpAddr::V4(v4) => format!("{v4}:{port}"),
        IpAddr::V6(v6) if v6.is_unspecified() => format!("[::1]:{port}"),
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
    }
}

/// Sanitizes an HTTP `Host` header before building `/api/health`'s `ws_base_url`, preventing
/// attacker-controlled host reflection, port spoofing, scheme/path injection, and CR/LF splitting.
#[must_use]
pub fn sanitize_health_ws_authority(
    host_header: Option<&str>,
    bound_addr: Option<SocketAddr>,
    allowed_origins: &[String],
) -> String {
    let fallback = canonical_bound_authority(bound_addr);
    let Some(raw_host) = host_header.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback;
    };
    let Ok((host, port_opt)) = parse_authority_host_and_port(raw_host) else {
        return fallback;
    };
    if !is_valid_strict_ascii_host(host) {
        return fallback;
    }
    let host_lower = host.trim_end_matches('.').to_ascii_lowercase();

    if let Some(addr) = bound_addr
        && port_opt == Some(addr.port())
    {
        let host_ok = if addr.ip().is_loopback() || addr.ip().is_unspecified() {
            matches!(host_lower.as_str(), "127.0.0.1" | "::1" | "localhost")
                || (!addr.ip().is_loopback()
                    && (host_lower
                        .parse::<IpAddr>()
                        .is_ok_and(|ip| !ip.is_unspecified() && !ip.is_multicast())
                        || is_local_os_hostname(&host_lower)))
        } else {
            host_lower.parse::<IpAddr>() == Ok(addr.ip()) || is_local_os_hostname(&host_lower)
        };
        if host_ok {
            return format_host_with_optional_port(&host_lower, port_opt);
        }
    }

    for entry in allowed_origins {
        match parse_strict_http_origin(entry) {
            Ok(allowed)
                if allowed.host_lower == host_lower
                    && (port_opt == allowed.explicit_port
                        || port_opt == Some(allowed.effective_port)) =>
            {
                return format_host_with_optional_port(&host_lower, port_opt);
            }
            Ok(_) => {}
            Err(err) => {
                tracing::debug!(origin = %entry, error = %err, "Skipped invalid configured CORS origin for health authority");
            }
        }
    }

    fallback
}

/// Returns `true` for IPv4 ranges always forbidden even for operator-configured proxy endpoints
/// (unspecified, CGNAT/cloud metadata `100.64.0.0/10`, link-local `169.254.0.0/16`, multicast,
/// reserved `240.0.0.0/4`, and broadcast).
const fn is_forbidden_operator_ssrf_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    let is_cgnat = o[0] == 100 && (o[1] & 0xC0) == 64;
    let is_reserved = o[0] >= 240;
    o[0] == 0
        || is_cgnat
        || v4.is_link_local()
        || v4.is_multicast()
        || v4.is_broadcast()
        || is_reserved
}

/// Returns `true` for IPv4 ranges forbidden on untrusted client-supplied `endpoint_url` values
/// (everything in `is_forbidden_operator_ssrf_ipv4` PLUS loopback `127/8`, RFC 1918 `10/8`,
/// `172.16/12`, `192.168/16`, IETF `192.0.0/24`, and benchmark `198.18/15`).
const fn is_forbidden_client_ssrf_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    let is_ietf_protocol = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let is_benchmark = o[0] == 198 && (o[1] & 0xFE) == 18;
    is_forbidden_operator_ssrf_ipv4(v4)
        || v4.is_loopback()
        || v4.is_private()
        || is_ietf_protocol
        || is_benchmark
}

const fn is_nat64_prefix(segs: [u16; 8]) -> bool {
    let well_known = segs[0] == 0x0064
        && segs[1] == 0xff9b
        && segs[2] == 0
        && segs[3] == 0
        && segs[4] == 0
        && segs[5] == 0;
    let local_use = segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001;
    well_known || local_use
}

const fn extract_ipv4_compatible_v6(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    if v6.is_unspecified() || v6.is_loopback() {
        return None;
    }
    let segs = v6.segments();
    if segs[0] == 0 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 && segs[4] == 0 && segs[5] == 0
    {
        let b = v6.octets();
        Some(Ipv4Addr::new(b[12], b[13], b[14], b[15]))
    } else {
        None
    }
}

const fn is_forbidden_operator_ssrf_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(mapped_v4) = v6.to_ipv4_mapped() {
        return is_forbidden_operator_ssrf_ipv4(mapped_v4);
    }
    if let Some(compat_v4) = extract_ipv4_compatible_v6(v6) {
        return is_forbidden_operator_ssrf_ipv4(compat_v4);
    }
    let segs = v6.segments();
    let is_aws_ec2_imds = segs[0] == 0xfd00 && segs[1] == 0x0ec2;
    let is_site_local = (segs[0] & 0xffc0) == 0xfec0;
    v6.is_unspecified()
        || v6.is_unicast_link_local()
        || v6.is_multicast()
        || is_aws_ec2_imds
        || is_site_local
        || is_nat64_prefix(segs)
}

const fn is_forbidden_client_ssrf_ipv6(v6: Ipv6Addr) -> bool {
    if v6.to_ipv4_mapped().is_some() || extract_ipv4_compatible_v6(v6).is_some() {
        return true;
    }
    let segs = v6.segments();
    let is_ula = (segs[0] & 0xfe00) == 0xfc00;
    let is_site_local = (segs[0] & 0xffc0) == 0xfec0;
    let is_teredo = segs[0] == 0x2001 && segs[1] == 0x0000;
    let is_doc = segs[0] == 0x2001 && segs[1] == 0x0db8;
    let is_6to4_private = if segs[0] == 0x2002 {
        let embedded = Ipv4Addr::new(
            (segs[1] >> 8) as u8,
            (segs[1] & 0xFF) as u8,
            (segs[2] >> 8) as u8,
            (segs[2] & 0xFF) as u8,
        );
        is_forbidden_client_ssrf_ipv4(embedded)
    } else {
        false
    };
    v6.is_unspecified()
        || v6.is_loopback()
        || v6.is_unicast_link_local()
        || v6.is_multicast()
        || is_ula
        || is_site_local
        || is_nat64_prefix(segs)
        || is_teredo
        || is_doc
        || is_6to4_private
}

/// Returns `true` when `ip` targets any private, loopback, CGNAT, ULA, IPv4-mapped, NAT64,
/// link-local, metadata, multicast, reserved, or unspecified address barred for client SSRF.
#[must_use]
pub const fn is_forbidden_client_ssrf_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_client_ssrf_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_client_ssrf_ipv6(v6),
    }
}

fn parse_endpoint_scheme_host_port(normalized: &str) -> Result<(&'static str, &str, u16), String> {
    let (scheme, default_port, after_scheme) =
        if let Some(rest) = normalized.strip_prefix("http://") {
            ("http", DEFAULT_HTTP_PORT, rest)
        } else if let Some(rest) = normalized.strip_prefix("https://") {
            ("https", DEFAULT_HTTPS_PORT, rest)
        } else {
            return Err(format!("Unsupported URL scheme in '{normalized}'"));
        };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port_opt) = parse_authority_host_and_port(authority)
        .map_err(|reason| format!("Invalid authority in endpoint_url: {reason}"))?;
    Ok((scheme, host, port_opt.unwrap_or(default_port)))
}

fn matches_configured_server_proxy(normalized: &str, configured_proxy: Option<&str>) -> bool {
    let Some(proxy) = configured_proxy.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let (Ok((c_scheme, c_host, c_port)), Ok((p_scheme, p_host, p_port))) = (
        parse_endpoint_scheme_host_port(normalized),
        parse_endpoint_scheme_host_port(proxy),
    ) else {
        return false;
    };
    c_scheme == p_scheme
        && c_port == p_port
        && c_host
            .trim_end_matches('.')
            .eq_ignore_ascii_case(p_host.trim_end_matches('.'))
}

/// Validates scheme, authority, and SSRF destination constraints on an LLM `endpoint_url`.
///
/// Rejects non-`http(s)` schemes, userinfo credentials, cloud metadata/CGNAT endpoints
/// (`169.254.0.0/16`, `100.64.0.0/10`, `fd00:ec2::254`, `metadata.google.internal`), NAT64
/// (`64:ff9b::/96`), link-local (`fe80::/10`), multicast, broadcast, unspecified (`0.0.0.0`, `::`),
/// and octal/hex IPv4 encodings.
///
/// # Errors
/// Returns a descriptive configuration error string if validation fails.
pub fn validate_and_normalize_endpoint_url(raw: &str, source_desc: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!(
            "Configuration error: invalid characters in Co-Producer LLM endpoint URL from {source_desc}"
        ));
    }
    let after_scheme = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| {
            format!(
                "Configuration error: invalid Co-Producer LLM endpoint URL '{trimmed}' from {source_desc} (expected http:// or https://)"
            )
        })?;
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let (raw_host, _port) = parse_authority_host_and_port(authority).map_err(|reason| {
        format!(
            "Configuration error: invalid authority in Co-Producer LLM endpoint URL '{trimmed}' from {source_desc} ({reason})"
        )
    })?;
    let host_clean = raw_host.trim_end_matches('.');
    let host_lower = host_clean.to_ascii_lowercase();
    if host_clean.is_empty()
        || BLOCKED_METADATA_HOSTS.iter().any(|b| host_lower == *b)
        || host_lower.ends_with(INTERNAL_DNS_SUFFIX)
    {
        return Err(format!(
            "Security error: blocked cloud metadata or internal host '{raw_host}' in {source_desc}"
        ));
    }
    match host_clean.parse::<IpAddr>() {
        Ok(ip) => {
            let forbidden = match ip {
                IpAddr::V4(v4) => is_forbidden_operator_ssrf_ipv4(v4),
                IpAddr::V6(v6) => is_forbidden_operator_ssrf_ipv6(v6),
            };
            if forbidden {
                return Err(format!(
                    "Security error: forbidden link-local, metadata, CGNAT, NAT64, multicast, or unspecified IP '{ip}' in {source_desc}"
                ));
            }
        }
        Err(_not_ip_literal) => {
            if host_clean.split('.').all(|lbl| {
                !lbl.is_empty()
                    && (lbl.bytes().all(|b| b.is_ascii_digit())
                        || lbl
                            .strip_prefix("0x")
                            .or_else(|| lbl.strip_prefix("0X"))
                            .is_some_and(|hx| {
                                !hx.is_empty() && hx.bytes().all(|b| b.is_ascii_hexdigit())
                            }))
            }) {
                return Err(format!(
                    "Security error: non-canonical numeric/hex/octal IP literal '{raw_host}' rejected in {source_desc}"
                ));
            }
            if !is_valid_strict_ascii_host(host_clean) {
                return Err(format!(
                    "Security error: invalid hostname '{raw_host}' in {source_desc}"
                ));
            }
        }
    }
    Ok(trimmed.to_string())
}

/// Validates a client-supplied `endpoint_url` override with a pluggable DNS resolver and explicit
/// server proxy configuration (used by [`sanitize_http_client_agent_endpoint`] and unit tests).
///
/// # Errors
/// Returns a security error string whenever `raw` targets private/RFC1918, loopback, CGNAT, ULA,
/// IPv4-mapped, NAT64, link-local, metadata, multicast, unspecified, unconfigured overrides in
/// `LoopbackOnly` mode, or hostnames resolving to any forbidden IP (DNS rebinding).
pub fn sanitize_client_agent_endpoint_with_resolver<F>(
    raw: Option<&str>,
    allow_custom_remote: bool,
    configured_server_proxy: Option<&str>,
    resolve_host: F,
) -> Result<Option<String>, String>
where
    F: FnOnce(&str, u16) -> Result<Vec<IpAddr>, String>,
{
    let Some(candidate) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let normalized = validate_and_normalize_endpoint_url(candidate, "endpoint_url")?;
    if matches_configured_server_proxy(&normalized, configured_server_proxy) {
        return Ok(Some(normalized));
    }
    let (_scheme, host, port) = parse_endpoint_scheme_host_port(&normalized)?;
    let host_clean = host.trim_end_matches('.');
    let host_lower = host_clean.to_ascii_lowercase();
    if host_lower == "localhost"
        || LOCAL_DNS_SUFFIXES
            .iter()
            .any(|suffix| host_lower.ends_with(suffix))
    {
        return Err(format!(
            "Security error: loopback or mDNS host '{host_clean}' is forbidden in client endpoint_url"
        ));
    }

    match host_clean.parse::<IpAddr>() {
        Ok(ip) => {
            if is_forbidden_client_ssrf_ip(ip) {
                return Err(format!(
                    "Security error: private, loopback, CGNAT, ULA, IPv4-mapped, NAT64, or special-use IP '{ip}' is forbidden in client endpoint_url"
                ));
            }
            if !allow_custom_remote {
                return Err(String::from(
                    "Security error: unconfigured client endpoint_url override is forbidden (set TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT=1 to permit verified public endpoints)",
                ));
            }
            return Ok(Some(normalized));
        }
        Err(err) => {
            tracing::trace!(host = %host_clean, error = %err, "Endpoint host is a DNS name rather than an IP literal");
        }
    }

    if !allow_custom_remote {
        return Err(String::from(
            "Security error: unconfigured client endpoint_url override is forbidden (set TONA_SERVER_ALLOW_CUSTOM_AGENT_ENDPOINT=1 to permit verified public endpoints)",
        ));
    }

    let resolved_ips = resolve_host(host_clean, port)?;
    if resolved_ips.is_empty() {
        return Err(format!(
            "Security error: hostname '{host_clean}' in endpoint_url resolved to zero addresses"
        ));
    }
    for ip in resolved_ips {
        if is_forbidden_client_ssrf_ip(ip) {
            return Err(format!(
                "Security error: hostname '{host_clean}' resolved to forbidden private/loopback/metadata IP '{ip}' (DNS rebinding blocked)"
            ));
        }
    }
    Ok(Some(normalized))
}

fn resolve_hostname_ips(host: &str, port: u16) -> Result<Vec<IpAddr>, String> {
    let iter = (host, port).to_socket_addrs().map_err(|err| {
        format!("Security error: failed to resolve endpoint_url host '{host}': {err}")
    })?;
    Ok(iter.map(|sa| sa.ip()).collect())
}

/// Validates a client-supplied HTTP `/api/agent/chat` or `RunCoProducerAgent` `endpoint_url`.
///
/// Rejects all RFC 1918, CGNAT, ULA, IPv4-mapped, NAT64, loopback, link-local, metadata,
/// multicast, and unspecified destinations; rejects all non-configured overrides when
/// `allow_custom_remote` is `false`; and resolves DNS when `allow_custom_remote` is `true` to
/// defeat DNS-rebinding attacks against private/loopback/metadata addresses.
///
/// # Errors
/// Returns an error if `raw` is malformed, disallowed by policy, or targets/resolves to a forbidden IP.
pub fn sanitize_http_client_agent_endpoint(
    raw: Option<&str>,
    allow_custom_remote: bool,
) -> Result<Option<String>, String> {
    let configured_endpoint = crate::agent_tools::try_resolve_llm_endpoint().map_or_else(
        |err| {
            tracing::debug!(error = %err, "No configured server LLM endpoint during client endpoint validation");
            None
        },
        Some,
    );
    sanitize_client_agent_endpoint_with_resolver(
        raw,
        allow_custom_remote,
        configured_endpoint.as_deref(),
        resolve_hostname_ips,
    )
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::{
        OriginPolicyOutcome, collect_local_os_hostnames_from_sources, evaluate_request_origin,
        is_local_os_hostname, sanitize_health_ws_authority,
    };

    #[test]
    fn local_os_hostname_collector_accepts_machine_hosts_and_rejects_metadata_and_multicast() {
        let synthetic_hosts = "\
127.0.0.1\tlocalhost\n\
::1\tlocalhost ip6-localhost ip6-loopback\n\
ff02::1\tip6-allnodes\n\
0.0.0.0\tsinkhole.adblock.example\n\
169.254.169.254\tmetadata.google.internal metadata\n\
172.16.225.59\tstudio-box.corp.example.net studio-box # workstation entry\n";
        let names = collect_local_os_hostnames_from_sources(
            &["Studio-Box.Corp.Example.Net."],
            Some(synthetic_hosts),
        );
        assert!(names.contains(&String::from("studio-box.corp.example.net")));
        assert!(names.contains(&String::from("studio-box")));
        assert!(names.contains(&String::from("localhost")));
        assert!(!names.contains(&String::from("ip6-allnodes")));
        assert!(!names.contains(&String::from("sinkhole.adblock.example")));
        assert!(!names.contains(&String::from("metadata.google.internal")));
        assert!(!names.contains(&String::from("metadata")));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn unspecified_bind_allows_dynamic_local_os_fqdn_and_blocks_external_dns_rebinding() {
        let unspec_addr = SocketAddr::from(([0, 0, 0, 0], 3001));
        let loopback_addr = SocketAddr::from(([127, 0, 0, 1], 3001));

        let discovered = super::discover_local_os_hostnames();
        assert!(
            !discovered.is_empty(),
            "Expected at least one local OS hostname from the OS hostname call, HOSTNAME, or /etc/hosts"
        );
        for local_host in discovered {
            assert!(is_local_os_hostname(local_host));
            let host_hdr = format!("{local_host}:3001");
            let origin_hdr = format!("http://{local_host}:3001");
            assert_eq!(
                evaluate_request_origin(Some(&origin_hdr), Some(&host_hdr), Some(unspec_addr), &[]),
                OriginPolicyOutcome::Allowed(origin_hdr.clone()),
                "Same-origin local OS host '{local_host}' must be allowed on 0.0.0.0:3001"
            );
            assert_eq!(
                sanitize_health_ws_authority(Some(&host_hdr), Some(unspec_addr), &[]),
                host_hdr,
                "/api/health ws authority must preserve local OS host '{local_host}:3001' on 0.0.0.0:3001"
            );
            if local_host != "localhost" {
                assert_eq!(
                    evaluate_request_origin(
                        Some(&origin_hdr),
                        Some(&host_hdr),
                        Some(loopback_addr),
                        &[]
                    ),
                    OriginPolicyOutcome::Denied,
                    "Non-localhost OS hostname '{local_host}' must remain denied on strict 127.0.0.1 bind"
                );
            }
        }

        // Arbitrary external / DNS-rebinding domain MUST remain denied even when Origin == Host on 0.0.0.0:3001.
        let evil_host = "evil-rebind.example:3001";
        let evil_origin = "http://evil-rebind.example:3001";
        assert!(!is_local_os_hostname("evil-rebind.example"));
        assert_eq!(
            evaluate_request_origin(Some(evil_origin), Some(evil_host), Some(unspec_addr), &[]),
            OriginPolicyOutcome::Denied
        );
        assert_eq!(
            sanitize_health_ws_authority(Some(evil_host), Some(unspec_addr), &[]),
            "127.0.0.1:3001"
        );
    }
}
