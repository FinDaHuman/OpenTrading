//! Signing in to remote servers (Notion, Linear, Sentry, Atlassian…): discovery (RFC 9728, 8414), registering
//! this app as a client, PKCE, refreshing tokens.
//!
//! In the background (connecting, tool calls) stored tokens are used and may be refreshed, but nothing is
//! registered and no browser opens: the server shows as "cần đăng nhập". Only [`login`] does that, when the user
//! asks for it, and it stores nothing until it is done, so a sign-in given up leaves the old one working.

use crate::callback::{Callback, redirect_url};
use crate::config::OAuthConfig;
use crate::errors::Error;
use crate::http::Web;
use crate::secrets::{OAuthRecord, oauth_key, read_oauth, write_oauth};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use jiff::Timestamp;
use ot_base::paths::Home;
use ot_base::re;
use ot_base::store::Object;
use rand::RngCore;
use reqwest::StatusCode;
use reqwest::header::WWW_AUTHENTICATE;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use url::Url;

const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

/// Where a server sends people to sign in.
#[derive(Clone, Debug)]
pub struct Provider {
    /// The authorization server's address. Stored credentials belong to it.
    pub issuer: Url,
    metadata: Option<Value>,
    /// What the token is for, as the server writes it.
    resource: Option<String>,
    scopes: Option<String>,
}

fn other(text: impl Into<String>) -> Error {
    Error::Other(text.into())
}

fn at(base: &Url, path: &str) -> Url {
    let mut url = base.clone();
    url.set_path(path);
    url.set_query(None);
    url.set_fragment(None);
    url
}

/// A JSON object, or none when the address has none.
async fn get_json(client: &Web, url: Url) -> Result<Option<Value>, Error> {
    let request = client
        .get(url)
        .header("accept", "application/json")
        .header("mcp-protocol-version", "2025-11-25");
    let response = request
        .timeout(STEP_TIMEOUT)
        .send()
        .await
        .map_err(Error::network)?;
    let status = response.status();
    if status.is_client_error() {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(other(format!("HTTP {status} trying to load OAuth metadata")));
    }
    Ok(response.json::<Value>().await.ok().filter(Value::is_object))
}

/// The server's own word on who signs people in. `asks`: its `WWW-Authenticate` header.
async fn protected_resource(client: &Web, server: &Url, asks: Option<&str>) -> Result<Option<Value>, Error> {
    let named = asks
        .and_then(|a| re!(r#"resource_metadata="?([^",\s]+)"?"#).captures(a))
        .and_then(|m| Url::parse(&m[1]).ok());
    // Its own page, never another host's.
    if let Some(named) = named.filter(|n| n.origin() == server.origin()) {
        return get_json(client, named).await;
    }
    let path = server.path().trim_end_matches('/');
    let found = get_json(
        client,
        at(server, &format!("/.well-known/oauth-protected-resource{path}")),
    )
    .await?;
    if found.is_some() || path.is_empty() {
        return Ok(found);
    }
    get_json(client, at(server, "/.well-known/oauth-protected-resource")).await
}

pub async fn discover(server: &Url, asks: Option<&str>) -> Result<Provider, Error> {
    let client = Web::new()?;
    let about = protected_resource(&client, server, asks)
        .await
        .unwrap_or_default();
    let resource = about.as_ref().and_then(|a| a["resource"].as_str());
    if let Some(resource) = resource {
        // The token must be for this server: a longer path of the same address.
        let ours = Url::parse(resource).is_ok_and(|r| {
            let path = |u: &Url| format!("{}/", u.path().trim_end_matches('/'));
            r.origin() == server.origin() && path(server).starts_with(&path(&r))
        });
        if !ours {
            return Err(other(format!(
                "Protected resource {resource} does not match expected {server} (or origin)"
            )));
        }
    }
    let issuer = about
        .as_ref()
        .and_then(|a| Url::parse(a["authorization_servers"][0].as_str()?).ok());
    let issuer = issuer.unwrap_or_else(|| at(server, "/"));
    let path = issuer.path().trim_end_matches('/').to_owned();
    let mut pages = vec![
        format!("/.well-known/oauth-authorization-server{path}"),
        format!("/.well-known/openid-configuration{path}"),
    ];
    if !path.is_empty() {
        pages.push(format!("{path}/.well-known/openid-configuration"));
    }
    let mut metadata = None;
    for page in pages {
        metadata = get_json(&client, at(&issuer, &page))
            .await?
            .filter(|m| m["token_endpoint"].is_string());
        if metadata.is_some() {
            break;
        }
    }
    // What the server asks for now, before all it could ask for.
    let asked = asks
        .and_then(|a| re!(r#"\bscope="([^"]+)""#).captures(a))
        .map(|m| m[1].to_owned());
    let scopes = about.as_ref().and_then(|a| a["scopes_supported"].as_array());
    let scopes = scopes.map(|list| {
        list.iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    });
    Ok(Provider {
        issuer,
        metadata,
        resource: resource.map(str::to_owned),
        scopes: asked.or(scopes).filter(|s| !s.is_empty()),
    })
}

impl Provider {
    fn endpoint(&self, key: &str, fallback: &str) -> Result<Url, Error> {
        match &self.metadata {
            None => Ok(at(&self.issuer, fallback)),
            Some(m) => {
                let url = m[key].as_str().and_then(|u| Url::parse(u).ok());
                url.filter(|u| matches!(u.scheme(), "https" | "http"))
                    .ok_or_else(|| other(format!("Incompatible auth server: does not support {key}")))
            }
        }
    }

    /// The server publishes where to sign in.
    pub fn is_known(&self) -> bool {
        self.metadata.is_some()
    }

    /// Whether this app can register itself.
    pub fn registers(&self) -> bool {
        self.endpoint("registration_endpoint", "/register").is_ok() && self.metadata.is_some()
    }

    fn supports(&self, key: &str, value: &str) -> bool {
        let list = self.metadata.as_ref().and_then(|m| m[key].as_array());
        list.is_none_or(|list| list.iter().any(|v| v == value))
    }

    /// Tokens for a code or a refresh token.
    async fn token(
        &self,
        client_info: &Object,
        mut form: Vec<(&'static str, String)>,
    ) -> Result<Object, Error> {
        let of = |key: &str| client_info.get(key).and_then(Value::as_str);
        let id = of("client_id").ok_or(Error::NeedsAuth)?;
        let secret = of("client_secret");
        const METHODS: &str = "token_endpoint_auth_methods_supported";
        let listed = self.metadata.as_ref().is_some_and(|m| m[METHODS].is_array());
        // How the server registered us, else the safest it takes.
        let method = of("token_endpoint_auth_method")
            .filter(|m| self.supports(METHODS, m))
            .unwrap_or(match secret {
                None => "none",
                Some(_) if !listed || self.supports(METHODS, "client_secret_basic") => "client_secret_basic",
                Some(_) => "client_secret_post",
            });
        form.extend(self.resource.iter().map(|r| ("resource", r.clone())));
        let mut request = Web::new()?
            .post(self.endpoint("token_endpoint", "/token")?)
            .header("accept", "application/json");
        if method == "client_secret_basic" {
            request = request.basic_auth(id, secret);
        } else {
            form.push(("client_id", id.to_owned()));
            form.extend(
                secret
                    .filter(|_| method == "client_secret_post")
                    .map(|s| ("client_secret", s.to_owned())),
            );
        }
        let response = request
            .form(&form)
            .timeout(STEP_TIMEOUT)
            .send()
            .await
            .map_err(Error::network)?;
        let status = response.status();
        let body = response.text().await.map_err(Error::network)?;
        let parsed: Value = ot_base::js::parse(&body).unwrap_or_default();
        // Some servers answer an error with 200.
        if let Some(code) = parsed["error"].as_str() {
            if matches!(code, "invalid_grant" | "invalid_client" | "unauthorized_client") {
                return Err(Error::Rpc {
                    code: 0,
                    message: code.into(),
                });
            }
            let about = parsed["error_description"].as_str().unwrap_or(code);
            return Err(other(format!("OAuth: {about}")));
        }
        if !status.is_success() {
            return Err(Error::Http {
                status: status.as_u16(),
                body,
            });
        }
        let Value::Object(mut tokens) = parsed else {
            return Err(other("OAuth: the token reply is not JSON"));
        };
        if !tokens.get("access_token").is_some_and(Value::is_string) {
            return Err(other("OAuth: the token reply holds no access_token"));
        }
        tokens.insert("issuer".into(), self.issuer.as_str().into());
        Ok(tokens)
    }

    async fn register(
        &self,
        redirect: &str,
        config: &OAuthConfig,
        scope: Option<&str>,
    ) -> Result<Object, Error> {
        let method = if config.client_secret.is_some() {
            "client_secret_post"
        } else {
            "none"
        };
        let mut about = json!({
            "client_name": "OpenTrading",
            "redirect_uris": [redirect],
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": method,
        });
        if let Some(scope) = scope {
            about["scope"] = scope.into();
        }
        let url = self
            .endpoint("registration_endpoint", "/register")
            .map_err(|_| no_registration("server không công bố registration_endpoint"))?;
        let response = Web::new()?
            .post(url)
            .json(&about)
            .timeout(STEP_TIMEOUT)
            .send()
            .await
            .map_err(Error::network)?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        let client = ot_base::js::parse::<Object>(&body)
            .ok()
            .filter(|c| status.is_success() && c.contains_key("client_id"));
        let mut client = client
            .ok_or_else(|| no_registration(&format!("HTTP {status} {}", crate::errors::clean(&body))))?;
        client.insert("issuer".into(), self.issuer.as_str().into());
        Ok(client)
    }
}

fn no_registration(why: &str) -> Error {
    other(format!(
        "Server không cho đăng ký ứng dụng tự động (DCR). Tạo OAuth app trên trang của nhà cung cấp, rồi thêm \"oauth\": {{ \"clientId\": \"…\" }} vào cấu hình server. Chi tiết: {why}"
    ))
}

/// Credentials of another authorization server are never sent to this one. 0.7.0 wrote its address as the server
/// spells it, without the last slash; some name none.
fn belongs(credentials: &Object, provider: &Provider) -> bool {
    let same = |i: &str| {
        Url::parse(i)
            .is_ok_and(|i| i.as_str().trim_end_matches('/') == provider.issuer.as_str().trim_end_matches('/'))
    };
    credentials.get("issuer").and_then(Value::as_str).is_none_or(same)
}

/// The server no longer knows this app: it has to register again.
fn forgot_client(error: &Error) -> bool {
    matches!(error, Error::Rpc { message, .. } if matches!(message.as_str(), "invalid_client" | "unauthorized_client"))
}

fn configured(config: &OAuthConfig) -> Option<Object> {
    let id = config.client_id.as_deref().filter(|id| !id.is_empty())?;
    let mut out = Object::from_iter([("client_id".to_owned(), id.into())]);
    out.extend(
        config
            .client_secret
            .as_deref()
            .map(|s| ("client_secret".to_owned(), s.into())),
    );
    Some(out)
}

fn expires_at(tokens: &Object) -> Option<i64> {
    let seconds = tokens
        .get("expires_in")
        .and_then(Value::as_f64)
        .filter(|s| *s > 0.0)?;
    Some(Timestamp::now().as_millisecond() + (seconds * 1000.0) as i64)
}

/// The stored sign-in of one server, used in the background.
pub struct SignIn {
    home: Home,
    key: String,
    server: Url,
    config: OAuthConfig,
    provider: Mutex<Option<Provider>>,
    /// Calls that all got a 401 share one refresh.
    refreshing: tokio::sync::Mutex<()>,
}

fn access(record: &OAuthRecord) -> Option<String> {
    record
        .tokens
        .as_ref()?
        .get("access_token")?
        .as_str()
        .map(str::to_owned)
}

impl SignIn {
    pub fn new(home: &Home, name: &str, server: &Url, raw_url: &str, config: OAuthConfig) -> Self {
        Self {
            home: home.clone(),
            key: oauth_key(name, raw_url),
            server: server.clone(),
            config,
            provider: Mutex::default(),
            refreshing: tokio::sync::Mutex::default(),
        }
    }

    pub fn token(&self) -> Option<String> {
        access(&read_oauth(&self.home, &self.key)?)
    }

    /// A new token for the one the server refused.
    pub async fn refresh(&self, refused: Option<&str>, asks: Option<&str>) -> Result<String, Error> {
        let _one = self.refreshing.lock().await;
        let mut record = read_oauth(&self.home, &self.key).ok_or(Error::NeedsAuth)?;
        // Another call, or another window, has done it.
        if let Some(token) = access(&record).filter(|t| Some(t.as_str()) != refused) {
            return Ok(token);
        }
        let old = record.tokens.take().ok_or(Error::NeedsAuth)?;
        let refresh = old
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or(Error::NeedsAuth)?
            .to_owned();
        let client = configured(&self.config)
            .or_else(|| record.client_info.clone())
            .ok_or(Error::NeedsAuth)?;
        let known = self
            .provider
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let provider = match known {
            Some(provider) => provider,
            None => discover(&self.server, asks).await?,
        };
        *self.provider.lock().unwrap_or_else(PoisonError::into_inner) = Some(provider.clone());
        if !belongs(&old, &provider) || !belongs(&client, &provider) {
            return Err(Error::NeedsAuth);
        }
        let form = vec![
            ("grant_type", "refresh_token".to_owned()),
            ("refresh_token", refresh.clone()),
        ];
        let mut tokens = match provider.token(&client, form).await {
            Ok(tokens) => tokens,
            // The sign-in is over: forget the tokens.
            Err(error @ Error::Rpc { .. }) => {
                record.expires_at = None;
                if forgot_client(&error) {
                    record.client_info = None;
                }
                let _ = write_oauth(&self.home, &self.key, &record);
                return Err(Error::NeedsAuth);
            }
            Err(error) => return Err(error),
        };
        tokens.entry("refresh_token").or_insert_with(|| refresh.into());
        let token = tokens
            .get("access_token")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        record.expires_at = expires_at(&tokens);
        record.tokens = Some(tokens);
        write_oauth(&self.home, &self.key, &record).map_err(Error::Other)?;
        Ok(token)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignedIn {
    No,
    Expired,
    Yes,
}

impl SignedIn {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::No => "none",
            Self::Expired => "expired",
            Self::Yes => "authenticated",
        }
    }
}

/// The stored sign-in of a server, for /mcp and `mcp list`.
pub fn status(home: &Home, name: &str, url: &str) -> SignedIn {
    let Some(record) = read_oauth(home, &oauth_key(name, url)) else {
        return SignedIn::No;
    };
    let Some(tokens) = &record.tokens else {
        return SignedIn::No;
    };
    let over = record
        .expires_at
        .is_some_and(|at| at < Timestamp::now().as_millisecond());
    if over && !tokens.contains_key("refresh_token") {
        SignedIn::Expired
    } else {
        SignedIn::Yes
    }
}

fn random() -> String {
    let mut bytes = [0; 32];
    rand::rng().fill_bytes(&mut bytes);
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

pub struct Login<'a> {
    pub home: &'a Home,
    pub name: &'a str,
    pub url: &'a str,
    pub config: &'a OAuthConfig,
    /// Hears the address to open.
    pub on_url: &'a (dyn Fn(&str) + Sync),
    pub cancel: &'a CancellationToken,
}

/// Registers this app if needed, sends the user to sign in, waits for the browser to come back, and stores the
/// tokens.
pub async fn login(login: Login<'_>) -> Result<(), Error> {
    match attempt(&login, false).await {
        // The app's own registration is gone there: once more with a new one.
        Err(error) if forgot_client(&error) && configured(login.config).is_none() => {
            attempt(&login, true).await
        }
        done => done,
    }
    .map_err(|e| match e {
        Error::Rpc { message, .. } => other(format!("OAuth: {message}")),
        e => e,
    })
}

async fn attempt(login: &Login<'_>, fresh: bool) -> Result<(), Error> {
    let &Login {
        home,
        name,
        url,
        config,
        on_url,
        cancel,
    } = login;
    let server = Url::parse(url).map_err(|e| other(format!("{url}: {e}")))?;
    // Asked without a token, the server says who signs people in.
    let ask = Web::new()?.post(server.clone()).header("accept", "application/json, text/event-stream").json(&json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": { "protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": { "name": "opentrading", "version": env!("CARGO_PKG_VERSION") } },
    }));
    let reply = ask.timeout(STEP_TIMEOUT).send().await.map_err(Error::network)?;
    let asks = reply
        .headers()
        .get(WWW_AUTHENTICATE)
        .filter(|_| reply.status() == StatusCode::UNAUTHORIZED);
    let asks = asks.and_then(|v| v.to_str().ok()).map(str::to_owned);
    drop(reply);
    let provider = discover(&server, asks.as_deref()).await?;

    let key = oauth_key(name, url);
    let mut record = read_oauth(home, &key).unwrap_or_else(|| OAuthRecord {
        server_url: url.into(),
        ..OAuthRecord::default()
    });
    let callback = match config.callback_port {
        Some(port) => Callback::listen(Some(port), true).await?,
        None => Callback::listen(record.callback_port, false).await?,
    };
    let redirect = redirect_url(callback.port);
    let scope = provider.scopes.clone().or_else(|| config.scope.clone());
    // A client is bound to its redirect address: on another port a new one is registered.
    let stored = record
        .client_info
        .take()
        .filter(|c| !fresh && record.callback_port == Some(callback.port) && belongs(c, &provider));
    let client = match configured(config).or_else(|| stored.clone()) {
        Some(client) => client,
        None => provider.register(&redirect, config, scope.as_deref()).await?,
    };
    if !provider.supports("response_types_supported", "code")
        || !provider.supports("code_challenge_methods_supported", "S256")
    {
        return Err(other(
            "Incompatible auth server: does not support the code flow with S256",
        ));
    }

    let (verifier, state) = (random(), random());
    let mut page = provider.endpoint("authorization_endpoint", "/authorize")?;
    {
        let mut query = page.query_pairs_mut();
        query.append_pair("response_type", "code");
        query.append_pair(
            "client_id",
            client
                .get("client_id")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        query.append_pair(
            "code_challenge",
            &BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier)),
        );
        query
            .append_pair("code_challenge_method", "S256")
            .append_pair("redirect_uri", &redirect)
            .append_pair("state", &state);
        if let Some(scope) = &scope {
            query.append_pair("scope", scope);
            if scope.contains("offline_access") {
                query.append_pair("prompt", "consent");
            }
        }
        query.extend_pairs(provider.resource.iter().map(|r| ("resource", r)));
    }
    on_url(page.as_str());
    let code = callback.code(&state, LOGIN_TIMEOUT, cancel).await?;
    let form = vec![
        ("grant_type", "authorization_code".to_owned()),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect),
    ];
    let tokens = provider.token(&client, form).await?;
    if configured(config).is_none() {
        (record.client_info, record.callback_port) = (Some(client), Some(callback.port));
    }
    record.expires_at = expires_at(&tokens);
    record.tokens = Some(tokens);
    write_oauth(home, &key, &record).map_err(Error::Other)
}
