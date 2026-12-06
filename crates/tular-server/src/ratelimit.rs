//! Per-IP rate limits (contract section 7), built directly on `governor` because the quota
//! depends on the route class, which a single `tower_governor` layer cannot express.
//! Classes: auth (`POST /login`, `/v1/signup`) 10/min, public (`/r/*`, `/v1/*` with a pk key)
//! 120/min, secret (other `/v1/*`, `/mcp`) 600/min. Other paths are not limited.
use crate::error::AppError;
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use governor::{Quota, RateLimiter, clock::DefaultClock, state::keyed::DefaultKeyedStateStore};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

type Keyed = RateLimiter<IpAddr, DefaultKeyedStateStore<IpAddr>, DefaultClock>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Auth,
    Public,
    Secret,
}

pub struct RateLimits {
    auth: Keyed,
    public: Keyed,
    secret: Keyed,
    trust_proxy: bool,
    calls: AtomicU64,
}

fn per_minute(n: u32) -> Quota {
    // n is a non-zero constant at every call site
    Quota::per_minute(NonZeroU32::new(n).unwrap_or(NonZeroU32::MIN))
}

impl RateLimits {
    pub fn new(trust_proxy: bool) -> Self {
        Self::with_quotas(trust_proxy, 10, 120, 600)
    }

    pub fn with_quotas(trust_proxy: bool, auth: u32, public: u32, secret: u32) -> Self {
        Self {
            auth: RateLimiter::keyed(per_minute(auth)),
            public: RateLimiter::keyed(per_minute(public)),
            secret: RateLimiter::keyed(per_minute(secret)),
            trust_proxy,
            calls: AtomicU64::new(0),
        }
    }

    pub fn check(&self, class: Class, ip: IpAddr) -> bool {
        // Drop idle keys now and then so the maps do not grow without bound.
        if self.calls.fetch_add(1, Ordering::Relaxed) % 4096 == 4095 {
            self.auth.retain_recent();
            self.public.retain_recent();
            self.secret.retain_recent();
        }
        let l = match class {
            Class::Auth => &self.auth,
            Class::Public => &self.public,
            Class::Secret => &self.secret,
        };
        l.check_key(&ip).is_ok()
    }
}

pub fn classify(method: &Method, path: &str, headers: &HeaderMap) -> Option<Class> {
    // Anything that sends mail, rotates a token or mints a session: the tight auth quota.
    let posts_mail = method == Method::POST
        && (path == "/login"
            || path == "/demo/checkout"
            || path.starts_with("/a/login/")
            || path.starts_with("/j/"));
    if posts_mail || path == "/v1/signup" || path == "/auth/verify" {
        return Some(Class::Auth);
    }
    if path.starts_with("/r/") || path.starts_with("/a/") {
        return Some(Class::Public);
    }
    if path == "/v1" || path.starts_with("/v1/") {
        let pk = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.trim_start_matches("Bearer ")
                    .trim()
                    .starts_with("tular_pk_")
            });
        return Some(if pk { Class::Public } else { Class::Secret });
    }
    if path == "/mcp" || path.starts_with("/mcp/") {
        return Some(Class::Secret);
    }
    None
}

/// Client IP. With `trust_proxy` the right-most `X-Forwarded-For` entry (the one our own
/// reverse proxy appended) wins; otherwise the socket peer. Falls back to 0.0.0.0 (tests).
pub fn client_ip(
    trust_proxy: bool,
    headers: &HeaderMap,
    peer: Option<&ConnectInfo<SocketAddr>>,
) -> IpAddr {
    if trust_proxy
        && let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse::<IpAddr>().ok())
    {
        return ip;
    }
    peer.map(|c| c.0.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

pub async fn middleware(
    State(limits): State<Arc<RateLimits>>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(class) = classify(req.method(), req.uri().path(), req.headers()) {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>();
        let ip = client_ip(limits.trust_proxy, req.headers(), peer);
        if !limits.check(class, ip) {
            return AppError::from(tular_core::Error::RateLimited).into_response();
        }
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        let h = HeaderMap::new();
        assert_eq!(classify(&Method::POST, "/login", &h), Some(Class::Auth));
        assert_eq!(classify(&Method::GET, "/login", &h), None);
        assert_eq!(
            classify(&Method::POST, "/a/login/shop", &h),
            Some(Class::Auth)
        );
        assert_eq!(classify(&Method::POST, "/j/shop", &h), Some(Class::Auth));
        assert_eq!(
            classify(&Method::POST, "/demo/checkout", &h),
            Some(Class::Auth)
        );
        assert_eq!(
            classify(&Method::GET, "/auth/verify", &h),
            Some(Class::Auth)
        );
        assert_eq!(
            classify(&Method::GET, "/a/sometoken", &h),
            Some(Class::Public)
        );
        assert_eq!(
            classify(&Method::GET, "/r/shop/ABC", &h),
            Some(Class::Public)
        );
        assert_eq!(
            classify(&Method::GET, "/v1/promos", &h),
            Some(Class::Secret)
        );
        let mut pk = HeaderMap::new();
        pk.insert(header::AUTHORIZATION, "Bearer tular_pk_x".parse().unwrap());
        assert_eq!(
            classify(&Method::GET, "/v1/config", &pk),
            Some(Class::Public)
        );
    }

    #[test]
    fn limiter_blocks_after_quota() {
        let l = RateLimits::with_quotas(false, 2, 2, 2);
        let ip = IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4));
        assert!(l.check(Class::Auth, ip));
        assert!(l.check(Class::Auth, ip));
        assert!(!l.check(Class::Auth, ip));
        assert!(l.check(Class::Auth, IpAddr::V4(Ipv4Addr::new(1, 2, 3, 5))));
    }

    #[test]
    fn forwarded_for_only_when_trusted() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "9.9.9.9, 5.6.7.8".parse().unwrap());
        assert_eq!(
            client_ip(true, &h, None),
            "5.6.7.8".parse::<IpAddr>().unwrap()
        );
        assert_eq!(
            client_ip(false, &h, None),
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        );
    }
}
