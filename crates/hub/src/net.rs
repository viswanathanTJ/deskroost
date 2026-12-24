//! The listening sockets: who may connect, and limits on connections that no route has seen yet.

use std::{
    fs::File,
    future::Future,
    io,
    net::{IpAddr, SocketAddr},
    path::Path,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    extract::connect_info::Connected,
    serve::{IncomingStream, Listener},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpSocket, UnixListener},
    sync::{OwnedSemaphorePermit, Semaphore, oneshot},
    time::{Instant, Sleep, sleep, timeout},
};

use crate::{
    Hub, HubError, Tuning,
    socket::{self, Io},
    web,
};

/// Longer than the heartbeat, so live WebSockets never reach it.
const SILENT: Duration = Duration::from_secs(60);
/// Small, so that a slow viewer's backlog stays in our queues, where terminals overtake JSON.
const SEND_BUFFER: u32 = 256 * 1024;

fn bind_tcp(address: SocketAddr) -> io::Result<TcpListener> {
    let socket = if address.is_ipv4() {
        TcpSocket::new_v4()?
    } else {
        TcpSocket::new_v6()?
    };
    socket.set_reuseaddr(true)?;
    // Accepted sockets inherit it.
    socket.set_send_buffer_size(SEND_BUFFER)?;
    socket.bind(address)?;
    socket.listen(256)
}

/// One way in, with its own limit, so that a crowd at one does not close the other.
struct Door<L> {
    listener: L,
    slots: Arc<Semaphore>,
}

impl<L: Listener> Door<L> {
    fn new(listener: L, t: &Tuning) -> Self {
        let slots = Arc::new(Semaphore::new(t.max_connections));
        Self { listener, slots }
    }

    async fn next(&mut self) -> (L::Io, L::Addr, Option<OwnedSemaphorePermit>) {
        // Never closed, so this cannot fail.
        let slot = self.slots.clone().acquire_owned().await.ok();
        let (stream, address) = self.listener.accept().await;
        (stream, address, slot)
    }
}

pub(crate) struct Doors {
    unix: Door<UnixListener>,
    tcp: Option<Door<TcpListener>>,
    pub allowed_uids: [u32; 2],
    head_within: Duration,
    /// After the listener, so the socket is closed before another hub can have the lock.
    _lock: File,
}

pub(crate) async fn bind(
    path: &Path,
    tcp: Option<SocketAddr>,
    t: &Tuning,
) -> Result<Doors, HubError> {
    let (unix, lock) = socket::bind(path, t.own_uid).await?;
    let tcp = tcp.map(bind_tcp).transpose()?;
    Ok(Doors {
        unix: Door::new(unix, t),
        tcp: tcp.map(|l| Door::new(l, t)),
        allowed_uids: [t.own_uid, t.proxy_uid],
        head_within: t.head_within,
        _lock: lock,
    })
}

pub(crate) async fn serve(
    hub: Hub,
    doors: Doors,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), HubError> {
    let mut slots = vec![doors.unix.slots.clone()];
    slots.extend(doors.tcp.as_ref().map(|d| d.slots.clone()));
    let app = web::router(hub.clone()).into_make_service_with_connect_info::<Peer>();
    let (stopping, stopped) = oneshot::channel();
    let routing = hub.0.routing.clone();
    let server = axum::serve(doors, app).with_graceful_shutdown(async move {
        shutdown.await;
        routing.stop();
        let _ = stopping.send(());
    });
    let give_up = async {
        // An error means the server ended by itself, which the other branch reports.
        if stopped.await.is_ok() {
            sleep(Duration::from_secs(3)).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        r = async { server.await } => r?,
        () = give_up => tracing::warn!("some connections did not end in time"),
    }
    // WebSockets are not part of the server's own wait; let their close messages go out.
    let all = hub.0.t.max_connections as u32;
    let _ = timeout(Duration::from_secs(2), async {
        for s in &slots {
            let _ = s.acquire_many(all).await;
        }
    })
    .await;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Via {
    Tcp(IpAddr),
    Unix { uid: u32 },
}

#[derive(Debug, Clone)]
pub(crate) struct Peer {
    pub via: Via,
    asked: Arc<AtomicBool>,
}

impl Peer {
    /// A complete request header has come, which ends the wait for the first one.
    pub fn has_asked(&self) {
        self.asked.store(true, Ordering::Relaxed);
    }
}

impl Connected<IncomingStream<'_, Doors>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Doors>) -> Self {
        stream.remote_addr().clone()
    }
}

type Accepted = (Box<dyn Io>, Via, Option<OwnedSemaphorePermit>);

async fn accept_unix(door: &mut Door<UnixListener>, allowed_uids: [u32; 2]) -> Accepted {
    loop {
        let (stream, _, slot) = door.next().await;
        match stream.peer_cred().map(|c| c.uid()) {
            Ok(uid) if allowed_uids.contains(&uid) => {
                return (Box::new(stream), Via::Unix { uid }, slot);
            }
            Ok(uid) => tracing::warn!(uid, "another user was refused at the socket"),
            Err(e) => tracing::warn!("a connection without a known user was refused: {e}"),
        }
    }
}

async fn accept_tcp(door: Option<&mut Door<TcpListener>>) -> Accepted {
    let Some(door) = door else {
        return std::future::pending().await;
    };
    let (stream, address, slot) = door.next().await;
    if let Err(e) = stream.set_nodelay(true) {
        tracing::debug!("no TCP_NODELAY: {e}");
    }
    (Box::new(stream), Via::Tcp(address.ip()), slot)
}

impl Doors {
    pub fn tcp_address(&self) -> Option<SocketAddr> {
        self.tcp.as_ref()?.listener.local_addr().ok()
    }
}

impl Listener for Doors {
    type Io = Conn;
    type Addr = Peer;

    async fn accept(&mut self) -> (Conn, Peer) {
        let (stream, via, slot) = tokio::select! {
            a = accept_unix(&mut self.unix, self.allowed_uids) => a,
            a = accept_tcp(self.tcp.as_mut()) => a,
        };
        let asked = Arc::<AtomicBool>::default();
        let conn = Conn {
            stream,
            _slot: slot,
            silent: Box::pin(sleep(SILENT)),
            first_head: Some((asked.clone(), Box::pin(sleep(self.head_within)))),
        };
        (conn, Peer { via, asked })
    }

    fn local_addr(&self) -> io::Result<Peer> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Fails when nothing moves in either direction for [`SILENT`], or when the first request header
/// is not complete in time, however steadily it trickles in.
pub(crate) struct Conn {
    stream: Box<dyn Io>,
    _slot: Option<OwnedSemaphorePermit>,
    silent: Pin<Box<Sleep>>,
    first_head: Option<(Arc<AtomicBool>, Pin<Box<Sleep>>)>,
}

impl Conn {
    fn moved(&mut self) {
        self.silent.as_mut().reset(Instant::now() + SILENT);
    }

    fn head_is_late(&mut self, cx: &mut Context<'_>) -> bool {
        let Some((asked, deadline)) = &mut self.first_head else {
            return false;
        };
        if asked.load(Ordering::Relaxed) {
            self.first_head = None;
            return false;
        }
        deadline.as_mut().poll(cx).is_ready()
    }
}

impl AsyncRead for Conn {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.head_is_late(cx) {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        let r = Pin::new(&mut self.stream).poll_read(cx, buf);
        if r.is_ready() {
            self.moved();
        } else if self.silent.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        r
    }
}

impl AsyncWrite for Conn {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.stream).poll_write(cx, buf);
        if r.is_ready() {
            self.moved();
        }
        r
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let r = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        if r.is_ready() {
            self.moved();
        }
        r
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }
}
