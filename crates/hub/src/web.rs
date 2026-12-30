//! HTTP: one gate that every request passes, the login API and the web app's files.

use std::{
    fmt,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequestParts, Query, Request, State},
    http::{
        HeaderMap, HeaderName, HeaderValue, Method, StatusCode,
        header::{self, HOST, ORIGIN},
        request::Parts,
    },
    middleware::{Next, from_fn, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::{any, get, post},
};
use deskroost_proto::{PcId, PcInfo};
use serde::Deserialize;
use serde_json::json;
use tower::ServiceExt;
use tower_http::{compression::Compression, services::ServeFile};

use crate::{
    Hub, HubError, PendingPc, agent,
    auth::{MIN_PASSWORD, RetryAfter, address_key},
    closing::Close,
    net::{Peer, Via},
    secret::{Digest32, Secret},
    setup_digest,
    store::{self, Replacement},
    viewer,
};

pub(crate) const AGENT_PATH: &str = "/ws/agent";
/// The `Host` of an agent that comes through the socket, where no public name applies.
pub(crate) const SOCKET_HOST: &str = "localhost";
const VIEWER_PATH: &str = "/ws";
const BODY_LIMIT: usize = 4 * 1024;

pub(crate) fn router(hub: Hub) -> Router {
    let extra = hub.0.extra.get().cloned().unwrap_or_default();
    let extra = extra.layer(from_fn(async |_: Session, req: Request, next: Next| {
        next.run(req).await
    }));
    Router::new()
        .route("/api/session", get(session_state))
        .route("/api/setup", post(setup))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/logout-all", post(logout_all))
        .route("/api/password", post(change_password))
        .route("/api/pcs/pending", get(pending))
        .route("/api/pcs/approve", post(approve))
        .route("/api/pcs/revoke", post(revoke))
        .route("/api/pcs/rename", post(rename))
        .route("/api/pcs/replacements", get(replacements))
        .route(VIEWER_PATH, any(viewer::upgrade))
        .route(AGENT_PATH, any(agent::upgrade))
        .fallback(fallback)
        .with_state(hub.clone())
        .merge(extra)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(from_fn_with_state(hub.clone(), gate))
}

// ---------------------------------------------------------------- refusals

pub(crate) struct Refusal(StatusCode, &'static str, Option<u64>);

impl Refusal {
    pub const fn new(status: StatusCode, error: &'static str) -> Self {
        Self(status, error, None)
    }
}

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        let mut res = (self.0, Json(json!({ "error": self.1 }))).into_response();
        if let Some(seconds) = self.2 {
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        res
    }
}

impl From<RetryAfter> for Refusal {
    fn from(r: RetryAfter) -> Self {
        Self(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_tries",
            Some(r.0.max(1)),
        )
    }
}

impl From<HubError> for Refusal {
    fn from(e: HubError) -> Self {
        match e {
            HubError::Busy => Self(StatusCode::TOO_MANY_REQUESTS, "busy", Some(2)),
            HubError::NoSuchCode | HubError::NoSuchPc => {
                Self::new(StatusCode::NOT_FOUND, "not_found")
            }
            HubError::BadName => Self::new(StatusCode::BAD_REQUEST, "bad_name"),
            HubError::NameTaken => Self::new(StatusCode::CONFLICT, "name_taken"),
            e => {
                tracing::error!("request failed: {e}");
                Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal")
            }
        }
    }
}

// ---------------------------------------------------------------- gate

/// Added by the gate for the handlers.
#[derive(Clone)]
struct Caller {
    client: Client,
    https: bool,
}

/// Exists only behind a checked session. Handlers take it as an argument, so a route that
/// forgets the gate cannot answer.
#[derive(Clone, Copy)]
pub(crate) struct Session(pub Digest32);

impl<S: Sync> FromRequestParts<S> for Session {
    type Rejection = Refusal;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Refusal> {
        parts
            .extensions
            .get::<Self>()
            .copied()
            .ok_or(LOGIN_REQUIRED)
    }
}

impl<S: Sync> FromRequestParts<S> for Caller {
    type Rejection = Refusal;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Refusal> {
        parts
            .extensions
            .get::<Self>()
            .cloned()
            .ok_or(Refusal::new(StatusCode::INTERNAL_SERVER_ERROR, "internal"))
    }
}

const LOGIN_REQUIRED: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, "login_required");
const WRONG_HOST: Refusal = Refusal::new(StatusCode::MISDIRECTED_REQUEST, "wrong_host");
const WRONG_ORIGIN: Refusal = Refusal::new(StatusCode::FORBIDDEN, "wrong_origin");
const SETUP_REQUIRED: Refusal = Refusal::new(StatusCode::FORBIDDEN, "setup_required");

async fn gate(State(hub): State<Hub>, mut req: Request, next: Next) -> Response {
    if let Some(ConnectInfo(peer)) = req.extensions().get::<ConnectInfo<Peer>>() {
        peer.has_asked();
    }
    let is_app_file = !is_under(req.uri().path(), "/api") && !is_under(req.uri().path(), "/ws");
    let mut res = match admit(&hub, &mut req).await {
        Err(refusal) => refusal.into_response(),
        // A body that trickles in must not hold a request forever.
        Ok(()) => match tokio::time::timeout(Duration::from_secs(30), next.run(req)).await {
            Ok(res) => res,
            Err(_) => Refusal::new(StatusCode::REQUEST_TIMEOUT, "timeout").into_response(),
        },
    };
    let h = res.headers_mut();
    let cache = match h.get(header::CACHE_CONTROL) {
        Some(c) if is_app_file && c == FOREVER => FOREVER,
        // Files may be kept but are always checked for a newer version.
        _ if is_app_file => "no-cache",
        _ => "no-store",
    };
    // A file of the user comes with a policy of its own, and may be shown inside the app.
    let own_policy = h.contains_key(header::CONTENT_SECURITY_POLICY);
    if !own_policy && let Ok(policy) = HeaderValue::from_str(&hub.0.policy) {
        h.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    for (name, value) in [
        (
            header::X_FRAME_OPTIONS,
            if own_policy { "SAMEORIGIN" } else { "DENY" },
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
        (
            HeaderName::from_static("cross-origin-resource-policy"),
            "same-origin",
        ),
        (header::CACHE_CONTROL, cache),
    ] {
        h.insert(name, HeaderValue::from_static(value));
    }
    res
}

fn is_under(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Host, Origin, setup, session, in this order. Everything not named here needs a session.
async fn admit(hub: &Hub, req: &mut Request) -> Result<(), Refusal> {
    let path = req.uri().path();
    let agent = path == AGENT_PATH;
    let viewer = path == VIEWER_PATH;
    let app_file = !is_under(path, "/api") && !is_under(path, "/ws");
    let public = app_file || matches!(path, "/api/session" | "/api/setup" | "/api/login");
    let before_setup = app_file || matches!(path, "/api/session" | "/api/setup");

    let host = only(req.headers(), HOST)?.ok_or(WRONG_HOST)?;
    if req.uri().authority().is_some_and(|a| a.as_str() != host) {
        return Err(WRONG_HOST);
    }
    let site = hub.0.origins.by_host(host);
    let origin = only(req.headers(), ORIGIN)?;
    if agent {
        if origin.is_some() || req.headers().contains_key(ORIGIN) {
            return Err(WRONG_ORIGIN);
        }
        let local = host == SOCKET_HOST && client_of(hub, req) == Client::ThisUser;
        if site.is_none() && !local {
            return Err(WRONG_HOST);
        }
        return if hub.0.is_set_up().await? {
            Ok(())
        } else {
            Err(SETUP_REQUIRED)
        };
    }

    let site = site.ok_or(WRONG_HOST)?;
    let reads_only = matches!(*req.method(), Method::GET | Method::HEAD);
    match origin {
        Some(o) if site.is(o) => {}
        None if reads_only && !viewer => {}
        _ => return Err(WRONG_ORIGIN),
    }
    let https = site.https;
    if !before_setup && !hub.0.is_set_up().await? {
        return Err(SETUP_REQUIRED);
    }
    if !public {
        let session = session_of(hub, req.headers(), https).await?;
        req.extensions_mut().insert(session.ok_or(LOGIN_REQUIRED)?);
    }
    let client = client_of(hub, req);
    req.extensions_mut().insert(Caller { client, https });
    Ok(())
}

/// The value of a header that may appear at most once.
fn only(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, Refusal> {
    const BAD: Refusal = Refusal::new(StatusCode::BAD_REQUEST, "bad_header");
    let mut all = headers.get_all(name).iter();
    let Some(first) = all.next() else {
        return Ok(None);
    };
    if all.next().is_some() {
        return Err(BAD);
    }
    first.to_str().map(Some).map_err(|_| BAD)
}

/// Where a request comes from, for limits and for the owner to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Client {
    /// The hub's own user, through the socket.
    ThisUser,
    Address(IpAddr),
    Unknown,
}

impl fmt::Display for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ThisUser => f.write_str("this PC"),
            Self::Address(ip) => ip.fmt(f),
            Self::Unknown => f.write_str("unknown"),
        }
    }
}

/// `X-Forwarded-For` counts only when the system's proxy sent it through the socket, and then only
/// its last entry, which that proxy wrote itself. Anyone else could write any address there.
pub(crate) fn client_of(hub: &Hub, req: &Request) -> Client {
    let Some(ConnectInfo(peer)) = req.extensions().get::<ConnectInfo<Peer>>() else {
        return Client::Unknown;
    };
    let uid = match peer.via {
        Via::Tcp(ip) => return Client::Address(ip.to_canonical()),
        Via::Unix { uid } => uid,
    };
    match req.headers().get_all("x-forwarded-for").iter().next_back() {
        None if uid == hub.0.t.own_uid => Client::ThisUser,
        Some(forwarded) if uid == hub.0.t.proxy_uid => forwarded
            .to_str()
            .ok()
            .and_then(|f| f.rsplit(',').next()?.trim().parse::<IpAddr>().ok())
            .map_or(Client::Unknown, |ip| Client::Address(ip.to_canonical())),
        _ => Client::Unknown,
    }
}

// ---------------------------------------------------------------- sessions

fn cookie_name(https: bool) -> &'static str {
    if https {
        "__Host-deskroost"
    } else {
        "deskroost"
    }
}

async fn session_of(
    hub: &Hub,
    headers: &HeaderMap,
    https: bool,
) -> Result<Option<Session>, Refusal> {
    let token = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == cookie_name(https))
        .and_then(|(_, value)| Secret::from_hex(value));
    let Some(token) = token else {
        return Ok(None);
    };
    let digest = session_digest(&token);
    Ok(hub
        .0
        .session_valid(digest)
        .await?
        .then_some(Session(digest)))
}

fn session_digest(token: &Secret) -> Digest32 {
    token.digest("session")
}

fn with_cookie(caller: &Caller, value: &str, max_age: i64, body: serde_json::Value) -> Response {
    let secure = if caller.https { "; Secure" } else { "" };
    let cookie = format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}",
        cookie_name(caller.https)
    );
    ([(header::SET_COOKIE, cookie)], Json(body)).into_response()
}

fn logged_in(hub: &Hub, caller: &Caller, token: &Secret) -> Response {
    let max_age = hub.0.t.session_max / 1000;
    with_cookie(
        caller,
        &token.to_hex(),
        max_age,
        json!({ "state": "ready" }),
    )
}

async fn session_state(
    State(hub): State<Hub>,
    caller: Caller,
    headers: HeaderMap,
) -> Result<Response, Refusal> {
    let state = if !hub.0.is_set_up().await? {
        "setup"
    } else if session_of(&hub, &headers, caller.https).await?.is_some() {
        "ready"
    } else {
        "login"
    };
    Ok(Json(json!({ "state": state })).into_response())
}

#[derive(Deserialize)]
struct SetupBody {
    code: String,
    password: String,
}

const WEAK: Refusal = Refusal::new(StatusCode::BAD_REQUEST, "password_too_short");

fn strong_enough(password: &str) -> Result<(), Refusal> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(WEAK);
    }
    Ok(())
}

async fn setup(
    State(hub): State<Hub>,
    caller: Caller,
    Json(body): Json<SetupBody>,
) -> Result<Response, Refusal> {
    const WRONG_CODE: Refusal = Refusal::new(StatusCode::FORBIDDEN, "wrong_or_expired_code");
    let hub_state = &hub.0;
    let address = address_key(caller.client);
    hub_state.limiter().take(&address, hub_state.clock.now())?;
    if hub_state.is_set_up().await? {
        return Err(WRONG_CODE);
    }
    strong_enough(&body.password)?;
    let digest = setup_digest(&body.code);
    let now = hub_state.clock.now();
    let good = hub_state
        .store
        .write(move |tx| store::check_setup_code(tx, digest, now))
        .await?;
    if !good {
        return Err(WRONG_CODE);
    }
    let phc = hub_state.hasher.hash(body.password).await?;
    let token = Secret::random();
    let session = session_digest(&token);
    let now = hub_state.clock.now();
    let won = hub_state
        .store
        .write(move |tx| store::finish_setup(tx, digest, &phc, session, now))
        .await?;
    if !won {
        return Err(WRONG_CODE);
    }
    remember(&hub, address).await?;
    tracing::info!("password set, setup finished");
    Ok(logged_in(&hub, &caller, &token))
}

async fn remember(hub: &Hub, address: String) -> Result<(), HubError> {
    let now = hub.0.clock.now();
    let stored = address.clone();
    let known = hub
        .0
        .store
        .write(move |tx| store::remember_address(tx, &stored, now))
        .await?;
    hub.0.limiter().succeeded(&address, known);
    Ok(())
}

/// The stored hash when the password is right. All failures look the same.
async fn check_password(hub: &Hub, address: &str, password: String) -> Result<String, Refusal> {
    const WRONG: Refusal = Refusal::new(StatusCode::UNAUTHORIZED, "wrong_password");
    let now = hub.0.clock.now();
    hub.0.limiter().take(address, now)?;
    let phc = hub.0.store.password().await?.ok_or(SETUP_REQUIRED)?;
    if hub.0.hasher.verify(password, phc.clone()).await? {
        Ok(phc)
    } else {
        tracing::warn!(address, "wrong password");
        Err(WRONG)
    }
}

#[derive(Deserialize)]
struct LoginBody {
    password: String,
}

async fn login(
    State(hub): State<Hub>,
    caller: Caller,
    Json(body): Json<LoginBody>,
) -> Result<Response, Refusal> {
    let address = address_key(caller.client);
    let phc = check_password(&hub, &address, body.password).await?;
    let token = Secret::random();
    let (session, now) = (session_digest(&token), hub.0.clock.now());
    let added = hub
        .0
        .store
        .write(move |tx| store::add_session(tx, &phc, session, now))
        .await?;
    if !added {
        return Err(LOGIN_REQUIRED);
    }
    remember(&hub, address).await?;
    Ok(logged_in(&hub, &caller, &token))
}

async fn logout(
    State(hub): State<Hub>,
    caller: Caller,
    Session(session): Session,
) -> Result<Response, Refusal> {
    hub.0
        .store
        .with(move |db| db.execute("DELETE FROM session WHERE token = ?1", [session.0]))
        .await?;
    hub.0.routing.end_sessions(|s, _| *s == session);
    Ok(with_cookie(&caller, "", 0, json!({ "state": "login" })))
}

async fn logout_all(
    State(hub): State<Hub>,
    caller: Caller,
    _: Session,
) -> Result<Response, Refusal> {
    hub.0
        .store
        .with(|db| db.execute("DELETE FROM session", []))
        .await?;
    hub.0.routing.end_sessions(|_, _| true);
    tracing::info!("all sessions ended");
    Ok(with_cookie(&caller, "", 0, json!({ "state": "login" })))
}

#[derive(Deserialize)]
struct PasswordBody {
    current: String,
    new: String,
}

async fn change_password(
    State(hub): State<Hub>,
    caller: Caller,
    _: Session,
    Json(body): Json<PasswordBody>,
) -> Result<Response, Refusal> {
    strong_enough(&body.new)?;
    let address = address_key(caller.client);
    let old = check_password(&hub, &address, body.current).await?;
    let new = hub.0.hasher.hash(body.new).await?;
    let token = Secret::random();
    let (session, now) = (session_digest(&token), hub.0.clock.now());
    let changed = hub
        .0
        .store
        .write(move |tx| store::change_password(tx, &old, &new, session, now))
        .await?;
    if !changed {
        return Err(LOGIN_REQUIRED);
    }
    hub.0.routing.end_sessions(|s, _| *s != session);
    remember(&hub, address).await?;
    tracing::info!("password changed, all other sessions ended");
    Ok(logged_in(&hub, &caller, &token))
}

// ---------------------------------------------------------------- PCs

async fn pending(State(hub): State<Hub>, _: Session) -> Result<Json<Vec<PendingPc>>, Refusal> {
    Ok(Json(hub.pending_pcs().await?))
}

#[derive(Deserialize)]
struct ApproveBody {
    code: String,
}

async fn approve(
    State(hub): State<Hub>,
    _: Session,
    Json(body): Json<ApproveBody>,
) -> Result<Json<PcInfo>, Refusal> {
    hub.0.limiter().take_approval(hub.0.clock.now())?;
    let pc = hub.approve_pc(&body.code).await?;
    hub.0.limiter().approved();
    Ok(Json(pc))
}

#[derive(Deserialize)]
struct RenameBody {
    pc: PcId,
    name: String,
}

async fn rename(
    State(hub): State<Hub>,
    _: Session,
    Json(body): Json<RenameBody>,
) -> Result<StatusCode, Refusal> {
    hub.rename_pc(&body.pc, &body.name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The last time each PC's link was taken over by a new one. Two different addresses may mean that
/// its key was copied.
async fn replacements(
    State(hub): State<Hub>,
    _: Session,
) -> Result<Json<Vec<Replacement>>, Refusal> {
    let all = hub.0.store.with(|db| store::replacements(db)).await?;
    Ok(Json(all))
}

#[derive(Deserialize)]
struct RevokeBody {
    pc: PcId,
}

async fn revoke(
    State(hub): State<Hub>,
    _: Session,
    Json(body): Json<RevokeBody>,
) -> Result<StatusCode, Refusal> {
    hub.revoke_pc(&body.pc).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- files

async fn fallback(State(hub): State<Hub>, req: Request) -> Response {
    const NOT_FOUND: Refusal = Refusal::new(StatusCode::NOT_FOUND, "not_found");
    let path = req.uri().path();
    if is_under(path, "/api") || is_under(path, "/ws") {
        return NOT_FOUND.into_response();
    }
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Some(root) = &hub.0.web_dir else {
        return NOT_FOUND.into_response();
    };
    let file = match find_file(root, path).await {
        Some(file) => {
            if path == MANIFEST
                && let Some(named) = named_manifest(&file, req.uri()).await
            {
                return ([(header::CONTENT_TYPE, "application/manifest+json")], named)
                    .into_response();
            }
            Some(file)
        }
        None => find_file(root, "/index.html").await,
    };
    let Some(file) = file else {
        return NOT_FOUND.into_response();
    };
    // Not for the start page, which also stands in for a file that does not exist.
    let named_by_content = is_under(path, "/assets") && !file.ends_with("index.html");
    match Compression::new(ServeFile::new(file)).oneshot(req).await {
        Ok(res) => {
            let mut res = res.map(Body::new);
            let good = res.status().is_success() || res.status() == StatusCode::NOT_MODIFIED;
            if named_by_content && good {
                let forever = HeaderValue::from_static(FOREVER);
                res.headers_mut().insert(header::CACHE_CONTROL, forever);
            }
            res
        }
        Err(never) => match never {},
    }
}

/// The names of these files change with their content. A phone that opens the page again saves asking for them.
const FOREVER: &str = "max-age=31536000, immutable";

const MANIFEST: &str = "/manifest.webmanifest";
const LONGEST_NAME: usize = 30;

/// Browsers install the app under the name in this file. `?name=` puts another one there.
async fn named_manifest(file: &Path, uri: &axum::http::Uri) -> Option<String> {
    #[derive(Deserialize)]
    struct Named {
        name: String,
    }
    let Query(Named { name }) = Query::try_from_uri(uri).ok()?;
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(LONGEST_NAME).collect();
    if name.is_empty() {
        return None;
    }
    let text = tokio::fs::read_to_string(file).await.ok()?;
    let mut all: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).ok()?;
    all.insert("name".into(), name.clone().into());
    all.insert("short_name".into(), name.into());
    serde_json::to_string(&all).ok()
}

/// `None` unless the path names a real file inside `root` after following links.
async fn find_file(root: &Path, path: &str) -> Option<PathBuf> {
    // The app's own files need no escapes or hidden names, so such a path is never a file.
    let plain = path
        .strip_prefix('/')?
        .split('/')
        .all(|part| !part.is_empty() && !part.starts_with('.') && !part.contains(['%', '\\']));
    if !plain {
        return None;
    }
    let file = tokio::fs::canonicalize(root.join(&path[1..])).await.ok()?;
    let inside = file.starts_with(root) && tokio::fs::metadata(&file).await.ok()?.is_file();
    inside.then_some(file)
}

pub(crate) fn close_frame(why: &Close) -> axum::extract::ws::CloseFrame {
    axum::extract::ws::CloseFrame {
        code: why.code(),
        reason: why.reason().as_ref().into(),
    }
}
