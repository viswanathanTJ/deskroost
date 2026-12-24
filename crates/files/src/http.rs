//! Upload and download, served by the hub, which adds the login check.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use deskroost_proto::files::{FileId, PIECE, Reply, Req};
use deskroost_proto::{AgentReply, AgentReq, ApiError, PcId, Pcs};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::names::percent;
use crate::view::{self, Part, Trust};

/// The most one upload request may carry.
const MOST_BYTES: usize = 2 << 20;
/// A list of many paths, which the WebSocket would refuse.
const MOST_JSON: usize = 6 << 20;
/// Together, so that transfers leave room for everything else on the link to a PC.
const IN_FLIGHT: usize = 8;
/// Of one download.
const AHEAD: usize = 2;
/// Read to tell text from data.
const LOOK: u64 = 4096;
const TICKET_LIFE: Duration = Duration::from_secs(60);
const MOST_TICKETS: usize = 512;
/// The hub ends a request that has no answer after 30 s.
const UPLOAD_PATIENCE: Duration = Duration::from_secs(12);
const DOWNLOAD_PATIENCE: Duration = Duration::from_secs(90);

struct Transfers {
    pcs: Arc<dyn Pcs>,
    turn: Semaphore,
    tickets: Mutex<HashMap<String, Ticket>>,
}

#[derive(Clone)]
struct Ticket {
    pc: PcId,
    path: String,
    name: String,
    size: u64,
    file: FileId,
    made: Instant,
}

pub fn routes(pcs: Arc<dyn Pcs>) -> Router {
    let transfers = Arc::new(Transfers {
        pcs,
        turn: Semaphore::new(IN_FLIGHT),
        tickets: Mutex::default(),
    });
    Router::new()
        .route("/api/files/download", post(ticket))
        .route("/api/files/download/{ticket}", any(download))
        .route("/api/files/raw/{pc}/{*path}", get(raw))
        .route(
            "/api/files/upload/{pc}/{id}/{offset}",
            post(upload).layer(DefaultBodyLimit::max(MOST_BYTES)),
        )
        .route(
            "/api/files/request",
            post(request).layer(DefaultBodyLimit::max(MOST_JSON)),
        )
        .with_state(transfers)
}

struct Refused(ApiError);

impl From<ApiError> for Refused {
    fn from(e: ApiError) -> Self {
        Self(e)
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            ApiError::NotFound(_) => StatusCode::NOT_FOUND,
            ApiError::BadRequest(_) => StatusCode::BAD_REQUEST,
            ApiError::Unavailable(_) | ApiError::Offline => StatusCode::SERVICE_UNAVAILABLE,
            ApiError::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(self.0)).into_response()
    }
}

impl Transfers {
    async fn once(&self, pc: &PcId, req: Req) -> Result<Reply, ApiError> {
        let _turn = self.turn.acquire().await.map_err(|_| ApiError::Internal)?;
        match self.pcs.request(pc, AgentReq::Files(req)).await? {
            AgentReply::Files(reply) => Ok(reply),
            _ => Err(ApiError::Internal),
        }
    }

    /// Only for requests that may run twice. A busy or briefly missing PC does not end a transfer.
    async fn patiently(&self, pc: &PcId, req: Req, patience: Duration) -> Result<Reply, ApiError> {
        let end = Instant::now() + patience;
        let mut wait = Duration::from_millis(100);
        loop {
            match self.once(pc, req.clone()).await {
                Err(ApiError::Unavailable(_) | ApiError::Offline)
                    if Instant::now() + wait < end =>
                {
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(Duration::from_secs(3));
                }
                result => return result,
            }
        }
    }

    async fn piece(
        &self,
        pc: &PcId,
        path: String,
        file: FileId,
        offset: u64,
        len: u64,
    ) -> Result<Bytes, ApiError> {
        let req = Req::Read {
            path,
            file,
            offset,
            len,
        };
        match self.patiently(pc, req, DOWNLOAD_PATIENCE).await? {
            Reply::Data(data) => STANDARD
                .decode(data)
                .map(Bytes::from)
                .map_err(|_| ApiError::Internal),
            _ => Err(ApiError::Internal),
        }
    }

    fn tickets(&self) -> std::sync::MutexGuard<'_, HashMap<String, Ticket>> {
        let mut all = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|_, t| t.made.elapsed() < TICKET_LIFE);
        all
    }
}

#[derive(Deserialize)]
struct Asked {
    pc: PcId,
    req: Req,
}

async fn request(
    State(t): State<Arc<Transfers>>,
    Json(asked): Json<Asked>,
) -> Result<Json<Reply>, Refused> {
    Ok(Json(t.once(&asked.pc, asked.req).await?))
}

#[derive(Deserialize)]
struct Wanted {
    pc: PcId,
    path: String,
}

#[derive(Serialize)]
struct Address {
    url: String,
}

async fn ticket(
    State(t): State<Arc<Transfers>>,
    Json(w): Json<Wanted>,
) -> Result<Json<Address>, Refused> {
    let Reply::File(file) = t
        .once(
            &w.pc,
            Req::Open {
                path: w.path.clone(),
            },
        )
        .await?
    else {
        return Err(ApiError::Internal.into());
    };
    let ticket = format!("{:032x}", rand::random::<u128>());
    let mut all = t.tickets();
    if all.len() >= MOST_TICKETS {
        return Err(ApiError::Unavailable("too many downloads at once".into()).into());
    }
    let url = format!("/api/files/download/{ticket}");
    all.insert(
        ticket,
        Ticket {
            pc: w.pc,
            path: w.path,
            name: file.name,
            size: file.size,
            file: file.file,
            made: Instant::now(),
        },
    );
    Ok(Json(Address { url }))
}

async fn download(
    State(t): State<Arc<Transfers>>,
    method: axum::http::Method,
    Path(ticket): Path<String>,
) -> Result<Response, Refused> {
    // HEAD must not use the ticket up.
    if method != axum::http::Method::GET {
        return Ok(StatusCode::METHOD_NOT_ALLOWED.into_response());
    }
    let ticket = t.tickets().remove(&ticket);
    let ticket = ticket
        .ok_or_else(|| ApiError::NotFound("this download link was used or is too old".into()))?;
    let headers = [
        (
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        ),
        (header::CONTENT_LENGTH, HeaderValue::from(ticket.size)),
        (header::CONTENT_DISPOSITION, disposition(&ticket.name)),
    ];
    let body = body(t, ticket.pc, ticket.path, ticket.file, 0..ticket.size);
    Ok((headers, body).into_response())
}

fn body(t: Arc<Transfers>, pc: PcId, path: String, file: FileId, bytes: Range<u64>) -> Body {
    let end = bytes.end;
    let pieces = stream::iter(bytes.step_by(PIECE as usize))
        .map(move |offset| {
            let (t, pc, path) = (t.clone(), pc.clone(), path.clone());
            async move {
                let len = PIECE.min(end - offset);
                t.piece(&pc, path, file, offset, len).await
            }
        })
        .buffered(AHEAD)
        // The browser sees a broken connection, and so a failed download, never a short file.
        .inspect_err(|e| tracing::warn!("a download ended early: {e}"));
    Body::from_stream(pieces)
}

/// The file itself, at an address that stays the same. The hub adds the login check, and
/// `Trust` says what the file may do in the browser.
async fn raw(
    State(t): State<Arc<Transfers>>,
    Path((pc, path)): Path<(PcId, String)>,
    headers: HeaderMap,
) -> Result<Response, Refused> {
    let path = format!("/{path}");
    let open = Req::Open { path: path.clone() };
    let Reply::File(file) = t.patiently(&pc, open, UPLOAD_PATIENCE).await? else {
        return Err(ApiError::Internal.into());
    };
    let (kind, trust) = match view::kind(&file.name) {
        Some(known) => known,
        None => {
            let len = file.size.min(LOOK);
            let start = if len == 0 {
                Bytes::new()
            } else {
                t.piece(&pc, path.clone(), file.file, 0, len).await?
            };
            if view::is_text(&start) {
                ("text/plain; charset=utf-8", Trust::Still)
            } else {
                ("application/octet-stream", Trust::Still)
            }
        }
    };
    let (status, bytes) = match view::part(&headers, file.size) {
        Part::Whole => (StatusCode::OK, 0..file.size),
        Part::Some(from, to) => (StatusCode::PARTIAL_CONTENT, from..to),
        // Nothing of an empty file is a part, and it is not an error to look at one.
        Part::Outside if file.size == 0 => (StatusCode::OK, 0..0),
        Part::Outside => {
            let all = [(header::CONTENT_RANGE, format!("bytes */{}", file.size))];
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, all).into_response());
        }
    };
    let mut res = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CONTENT_LENGTH, bytes.end - bytes.start)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_SECURITY_POLICY, trust.policy());
    if status == StatusCode::PARTIAL_CONTENT {
        let range = format!("bytes {}-{}/{}", bytes.start, bytes.end - 1, file.size);
        res = res.header(header::CONTENT_RANGE, range);
    }
    res.body(body(t, pc, path, file.file, bytes))
        .map_err(|_| ApiError::Internal.into())
}

/// Always a download. Old browsers read the plain name, all others the exact one.
fn disposition(name: &str) -> HeaderValue {
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && !"\"\\%;/".contains(c) || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let exact = percent(name.as_bytes(), b"");
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{plain}\"; filename*=UTF-8''{exact}"
    ))
    .unwrap_or(HeaderValue::from_static("attachment"))
}

async fn upload(
    State(t): State<Arc<Transfers>>,
    Path((pc, id, offset)): Path<(PcId, u64, u64)>,
    body: Bytes,
) -> Result<Json<u64>, Refused> {
    let mut at = offset;
    for piece in body.chunks(PIECE as usize) {
        let req = Req::Write {
            id,
            offset: at,
            data: STANDARD.encode(piece),
        };
        let Reply::Received(received) = t.patiently(&pc, req, UPLOAD_PATIENCE).await? else {
            return Err(ApiError::Internal.into());
        };
        at = received.max(at + piece.len() as u64);
    }
    Ok(Json(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_name_is_a_safe_header() {
        let d = |n: &str| {
            disposition(n)
                .to_str()
                .map(str::to_owned)
                .unwrap_or_default()
        };
        assert_eq!(
            d("a b.txt"),
            "attachment; filename=\"a b.txt\"; filename*=UTF-8''a%20b.txt"
        );
        assert_eq!(
            d("é\"\r\nSet-Cookie: x\\.html"),
            "attachment; filename=\"____Set-Cookie: x_.html\"; filename*=UTF-8''%C3%A9%22%0D%0ASet-Cookie%3A%20x%5C.html"
        );
    }
}
