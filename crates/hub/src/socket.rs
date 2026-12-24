//! The Unix socket through which the local agent and Tailscale Serve reach the hub. Unlike a TCP
//! port, another account on this PC can neither take it over nor connect to it.

use std::{
    fs::{
        DirBuilder, File, OpenOptions, Permissions, remove_file, set_permissions, symlink_metadata,
    },
    io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};

use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{UnixListener, UnixStream},
};

use crate::HubError;

pub(crate) trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

/// The user this process acts as.
pub(crate) fn own_uid() -> u32 {
    // SAFETY: matches the C declaration on Linux; it takes nothing and cannot fail.
    unsafe extern "C" {
        safe fn geteuid() -> u32;
    }
    geteuid()
}

/// The returned lock must live as long as the listener: it keeps a second hub away.
pub(crate) async fn bind(path: &Path, own: u32) -> Result<(UnixListener, File), HubError> {
    let bad = |why: &str| HubError::Config(format!("socket {}: {why}", path.display()));
    let folder = path
        .parent()
        .filter(|_| path.is_absolute())
        .ok_or_else(|| bad("must be an absolute path"))?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let meta = symlink_metadata(folder)?;
    if !meta.is_dir() || meta.uid() != own || meta.mode() & 0o777 != 0o700 {
        return Err(bad(
            "its folder must be a real folder of this user with mode 0700",
        ));
    }

    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(lock_path)?;
    let in_use = || HubError::SocketInUse(path.to_owned());
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => in_use(),
        std::fs::TryLockError::Error(e) => e.into(),
    })?;

    match symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(m) if !m.file_type().is_socket() => {
            return Err(bad("something else has this name"));
        }
        Ok(_) => match UnixStream::connect(path).await {
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => remove_file(path)?,
            _ => return Err(in_use()),
        },
    }
    let listener = UnixListener::bind(path)?;
    set_permissions(path, Permissions::from_mode(0o600))?;
    Ok((listener, lock))
}

/// Fails before anything is sent when another user listens there.
pub(crate) async fn connect(path: &Path, owner: u32) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(path).await?;
    let uid = stream.peer_cred()?.uid();
    if uid != owner {
        return Err(io::Error::other(format!(
            "the hub's socket belongs to user {uid}, nothing was sent"
        )));
    }
    Ok(stream)
}
