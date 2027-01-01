//! Who is asking: the signed-in account, or without sign-in the browser, known by a cookie this
//! server sets. Also turns away requests and sockets from other sites.

use std::sync::Arc;

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use dumpster_kit_oidc::{Oidc, OidcConfig, SessionUser};
use sha2::{Digest, Sha256};
use url::{Host, Url};

/// The cookie that names a browser where there is no sign-in.
pub const BROWSER_COOKIE: &str = "play_browser";
/// The longest a browser keeps a cookie: 400 days.
const BROWSER_COOKIE_SECS: u32 = 400 * 86_400;

/// Sign-in against a provider, and the address the site is reached at through it.
#[derive(Clone)]
pub struct SignIn {
    pub(crate) oidc: Arc<Oidc>,
    pub(crate) origin: String,
}

impl SignIn {
    /// Reaches the provider. A failure is a failed startup.
    pub async fn discover(config: OidcConfig) -> Result<Self, String> {
        let url = Url::parse(&config.redirect_url)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .ok_or_else(|| format!("not a web address: {}", config.redirect_url))?;
        let origin = url.origin().ascii_serialization();
        let oidc = Oidc::discover(config).await.map_err(|e| e.to_string())?;
        Ok(Self { oidc, origin })
    }

    /// Reads the kit's `PLAY_OIDC_*` settings: none of them means no sign-in, and any of them
    /// means all that the kit requires.
    pub async fn from_env() -> Result<Option<Self>, String> {
        let any =
            std::env::vars_os().any(|(name, _)| name.to_string_lossy().starts_with("PLAY_OIDC_"));
        if !any {
            return Ok(None);
        }
        let config = OidcConfig::from_env("PLAY").map_err(|e| e.to_string())?;
        Self::discover(config).await.map(Some)
    }
}

/// Who a request comes from. Seats belong to `key`.
#[derive(Clone, Debug)]
pub(crate) struct Person {
    pub key: String,
    /// The account's name, if it has one.
    pub name: Option<String>,
}

impl Person {
    pub fn signed_in(user: &SessionUser) -> Self {
        let name = user.name.trim();
        Self {
            key: user.sub.clone(),
            name: (!name.is_empty()).then(|| name.to_string()),
        }
    }

    /// The browser holding `token`. Only a hash of it is kept.
    pub fn browser(token: &str) -> Self {
        let hash = Sha256::digest(token.as_bytes());
        Self {
            key: hash.iter().map(|byte| format!("{byte:02x}")).collect(),
            name: None,
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Person {
    type Rejection = StatusCode;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let person = parts.extensions.get::<Person>().cloned();
        person.ok_or(StatusCode::UNAUTHORIZED)
    }
}

/// Behind the kit's layer: the signed-in account is the person.
pub(crate) async fn signed_in(mut req: Request, next: Next) -> Response {
    if let Some(person) = req.extensions().get::<SessionUser>().map(Person::signed_in) {
        req.extensions_mut().insert(person);
    }
    next.run(req).await
}

/// Without sign-in: the browser is the person, and one without a cookie is given the `fresh` token.
pub(crate) async fn browser(
    fresh: impl FnOnce() -> String,
    mut req: Request,
    next: Next,
) -> Response {
    let (token, set) = match cookie(req.headers()) {
        Some(token) => (token, None),
        None => {
            let token = fresh();
            let set = format!(
                "{BROWSER_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={BROWSER_COOKIE_SECS}"
            );
            (token, HeaderValue::from_str(&set).ok())
        }
    };
    req.extensions_mut().insert(Person::browser(&token));
    let mut response = next.run(req).await;
    if let Some(set) = set {
        response.headers_mut().append(header::SET_COOKIE, set);
    }
    response
}

fn cookie(headers: &HeaderMap) -> Option<String> {
    let all = headers.get_all(header::COOKIE).iter();
    all.filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, value)| *name == BROWSER_COOKIE && !value.is_empty())
        .map(|(_, value)| value.to_string())
}

/// The server's own address, as a browser's `Origin` may give it.
#[derive(Debug)]
pub(crate) enum Own {
    /// The one address of a site with sign-in.
    Site(String),
    /// Without sign-in: this machine, by any of its own names, at the listening port.
    Machine { port: u16 },
}

impl Own {
    fn is(&self, origin: &str) -> bool {
        match self {
            Self::Site(site) => origin == site,
            Self::Machine { port } => Url::parse(origin).is_ok_and(|url| {
                let local = match url.host() {
                    Some(Host::Domain(name)) => name == "localhost",
                    Some(Host::Ipv4(ip)) => ip.is_loopback(),
                    Some(Host::Ipv6(ip)) => ip.is_loopback(),
                    None => false,
                };
                local && url.scheme() == "http" && url.port_or_known_default() == Some(*port)
            }),
        }
    }
}

/// Refuses a request or socket that says it comes from a site other than `own`. A browser says so
/// on every request that changes something and on every socket.
pub(crate) async fn own_site(State(own): State<Arc<Own>>, req: Request, next: Next) -> Response {
    let mut origins = req.headers().get_all(header::ORIGIN).iter();
    if origins.any(|origin| !origin.to_str().is_ok_and(|origin| own.is(origin))) {
        let said = "requests from other sites are refused";
        return (StatusCode::FORBIDDEN, said).into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_sign_in_only_this_machine_at_this_port_is_its_own() {
        let own = Own::Machine { port: 80 };
        for origin in ["http://localhost", "http://127.0.0.1", "http://[::1]"] {
            assert!(own.is(origin), "{origin}");
        }
        for origin in [
            "null",
            "https://localhost",
            "http://localhost:8080",
            "http://localhost.evil.example",
            "http://192.168.1.5",
        ] {
            assert!(!own.is(origin), "{origin}");
        }
    }

    #[test]
    fn a_signed_in_person_is_their_sub_and_has_the_accounts_name_if_any() {
        let user = |name: &str| SessionUser {
            sub: "user-1".into(),
            email: "a@example.com".into(),
            name: name.into(),
            groups: Vec::new(),
            exp: 0,
            signed_in: 0,
        };
        let ann = Person::signed_in(&user("Ann"));
        assert_eq!(
            (ann.key.as_str(), ann.name.as_deref()),
            ("user-1", Some("Ann"))
        );
        assert_eq!(Person::signed_in(&user(" ")).name, None);
    }
}
