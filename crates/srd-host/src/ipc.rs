//! Local control of a running host, as lines of JSON.
//!
//! On Unix the socket sits in a folder only this user can open. On Windows the
//! default pipe security gives other users no write access.

use std::io;
use std::path::Path;
use std::sync::Arc;

use interprocess::local_socket::tokio::{Stream, prelude::*};
use interprocess::local_socket::{ListenerOptions, Name};
use serde::{Deserialize, Serialize};
use srd_proto::identity::DeviceId;
use srd_proto::pairing::Permissions;
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf,
};

use crate::host::{Host, HostEvent};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    Status,
    Pair,
    Confirm {
        permissions: Permissions,
    },
    Reject,
    SetPermissions {
        device: DeviceId,
        permissions: Permissions,
    },
    Revoke {
        device: DeviceId,
    },
    Disconnect,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Error { message: String },
    Link { link: String },
    Paired { name: String },
    Status(Status),
    Event(HostEvent),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Status {
    pub name: String,
    pub server: String,
    pub connected: bool,
    pub viewer: Option<String>,
    pub devices: Vec<Device>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: DeviceId,
    pub name: String,
    pub permissions: Permissions,
}

#[cfg(unix)]
fn name(dir: &Path) -> io::Result<Name<'static>> {
    use interprocess::local_socket::{GenericFilePath, ToFsName};
    dir.join("host.sock").to_fs_name::<GenericFilePath>()
}

#[cfg(windows)]
fn name(dir: &Path) -> io::Result<Name<'static>> {
    use interprocess::local_socket::{GenericNamespaced, ToNsName};
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    dir.hash(&mut hash);
    format!("srd-host-{:016x}", hash.finish()).to_ns_name::<GenericNamespaced>()
}

/// Fails if another host already runs with the same folder.
pub async fn listen(host: Arc<Host>, dir: &Path) -> io::Result<()> {
    if Stream::connect(name(dir)?).await.is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "SRD is already running",
        ));
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(dir.join("host.sock"));
    let listener = ListenerOptions::new().name(name(dir)?).create_tokio()?;
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok(stream) => {
                    let (reader, writer) = tokio::io::split(stream);
                    tokio::spawn(serve(host.clone(), reader, writer));
                }
                Err(e) => {
                    tracing::warn!("local control: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
        }
    });
    Ok(())
}

/// Answers requests and reports events until the other end closes.
pub async fn serve(
    host: Arc<Host>,
    reader: impl AsyncRead + Unpin,
    mut writer: impl AsyncWrite + Unpin,
) {
    let mut events = host.subscribe();
    let mut lines = BufReader::new(reader).lines();
    loop {
        let response = tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { return };
                match serde_json::from_str(&line) {
                    Ok(request) => handle(&host, request).await,
                    Err(e) => Response::Error { message: e.to_string() },
                }
            }
            Ok(event) = events.recv() => Response::Event(event),
        };
        let Ok(mut line) = serde_json::to_vec(&response) else {
            return;
        };
        line.push(b'\n');
        if writer.write_all(&line).await.is_err() || writer.flush().await.is_err() {
            return;
        }
    }
}

async fn handle(host: &Host, request: Request) -> Response {
    let done = |r: Result<(), String>| match r {
        Ok(()) => Response::Ok,
        Err(message) => Response::Error { message },
    };
    match request {
        Request::Status => Response::Status(Status {
            name: host.state.settings.name.clone(),
            server: host.state.settings.server.clone(),
            connected: host.is_connected(),
            viewer: host.viewer(),
            devices: host
                .state
                .paired()
                .into_iter()
                .map(|(id, p)| Device {
                    id,
                    name: p.peer.name,
                    permissions: p.permissions,
                })
                .collect(),
        }),
        Request::Pair => match host.start_pairing().await {
            Ok(link) => Response::Link {
                link: link.to_string(),
            },
            Err(message) => Response::Error { message },
        },
        Request::Confirm { permissions } => match host.confirm_pairing(permissions) {
            Ok(name) => Response::Paired { name },
            Err(message) => Response::Error { message },
        },
        Request::Reject => {
            host.reject_pairing();
            Response::Ok
        }
        Request::SetPermissions {
            device,
            permissions,
        } => done(host.set_permissions(device, permissions)),
        Request::Revoke { device } => done(host.revoke(device)),
        Request::Disconnect => {
            host.disconnect();
            Response::Ok
        }
    }
}

/// The other end, used by the command line.
pub struct Client {
    lines: tokio::io::Lines<BufReader<ReadHalf<Stream>>>,
    writer: WriteHalf<Stream>,
}

impl Client {
    pub async fn connect(dir: &Path) -> io::Result<Self> {
        let stream = Stream::connect(name(dir)?).await.map_err(|e| {
            io::Error::new(e.kind(), "SRD is not running; start it with: srd-host run")
        })?;
        let (reader, writer) = tokio::io::split(stream);
        Ok(Self {
            lines: BufReader::new(reader).lines(),
            writer,
        })
    }

    pub async fn send(&mut self, request: &Request) -> io::Result<()> {
        let mut line = serde_json::to_vec(request)?;
        line.push(b'\n');
        self.writer.write_all(&line).await
    }

    pub async fn next(&mut self) -> io::Result<Response> {
        let line = self.lines.next_line().await?;
        let line = line.ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        Ok(serde_json::from_str(&line)?)
    }

    /// Sends a request and skips events until its answer arrives.
    pub async fn ask(&mut self, request: &Request) -> io::Result<Response> {
        self.send(request).await?;
        loop {
            match self.next().await? {
                Response::Event(_) => {}
                response => return Ok(response),
            }
        }
    }
}
