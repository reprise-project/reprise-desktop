//! Where connections come from: [`TcpIntake`] listens on the configured port, follows it and
//! reports where it listens; [`crate::handover::HandOverIntake`] takes them from reprise-login.

use crate::control::Status;
use reprisebus::remote::PortError;
use repriseconf::remote::RemoteDesktop;
use repriselogin::handover::HandOver;
use reprisetls::tcp;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::Instant;

/// A port that is taken is tried again after this.
const RETRY: Duration = Duration::from_secs(10);

pub enum Arrival {
    /// A new connection and its peer, with an IPv4-mapped address given as IPv4.
    Connection { stream: TcpStream, peer: SocketAddr, admission: Admission },
    /// A connection reprise-login authenticated, with the exchange it ran so far.
    HandedOver { tcp: std::net::TcpStream, handover: Box<HandOver> },
    /// The listening address changed; every connection is ended.
    Moved,
}

/// What a connection must do to be let in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admission {
    /// Log in with the session user's password.
    Password,
    /// Nothing more: reprise-login logged `user` in.
    HandedOver { user: String },
}

pub trait Intake {
    fn next(&mut self) -> impl Future<Output = Arrival>;
}

/// Connections accepted on `ip` and the config's port; a change of the port rebinds.
pub struct TcpIntake {
    ip: IpAddr,
    port: u16,
    config: watch::Receiver<RemoteDesktop>,
    /// Its `listening` and `port_error` are kept here.
    status: watch::Sender<Status>,
    /// None until a port could be bound.
    listener: Option<TcpListener>,
    /// Kept here, as `next` is dropped and called again before it is due.
    retry: Instant,
}

impl TcpIntake {
    /// Binds at once; a bind error is reported and tried again every [`RETRY`].
    pub fn new(
        ip: IpAddr,
        mut config: watch::Receiver<RemoteDesktop>,
        status: watch::Sender<Status>,
    ) -> TcpIntake {
        let port = config.borrow_and_update().port;
        let listener = listen_on(ip, port, &status);
        TcpIntake { ip, port, config, status, listener, retry: Instant::now() + RETRY }
    }
}

impl Intake for TcpIntake {
    async fn next(&mut self) -> Arrival {
        loop {
            tokio::select! {
                Ok(()) = self.config.changed() => {
                    let wanted = self.config.borrow_and_update().port;
                    if wanted == self.port && self.listener.is_some() {
                        self.status.send_if_modified(|s| s.port_error.take().is_some());
                        continue;
                    }
                    let bound = listen_on(self.ip, wanted, &self.status);
                    let moved = self.listener.is_some();
                    if moved && bound.is_none() {
                        continue;
                    }
                    self.port = wanted;
                    self.listener = bound;
                    if moved {
                        return Arrival::Moved;
                    }
                }
                () = tokio::time::sleep_until(self.retry), if self.listener.is_none() => {
                    self.retry = Instant::now() + RETRY;
                    self.listener = listen_on(self.ip, self.port, &self.status);
                }
                accepted = accept(self.listener.as_ref()) => match accepted {
                    Ok((stream, peer)) => {
                        let peer = SocketAddr::new(peer.ip().to_canonical(), peer.port());
                        if let Err(e) = tcp::tune(&stream) {
                            log::warn!("{peer}: TCP options: {e}");
                        }
                        let admission = Admission::Password;
                        return Arrival::Connection { stream, peer, admission };
                    }
                    Err(e) => {
                        log::warn!("accept: {e}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                },
            }
        }
    }
}

fn listen_on(ip: IpAddr, port: u16, status: &watch::Sender<Status>) -> Option<TcpListener> {
    let bound = tcp::bind(SocketAddr::new(ip, port));
    match bound.and_then(|l| Ok((l.local_addr()?, l))) {
        Ok((addr, l)) => {
            log::info!("listening on {addr}");
            status.send_modify(|s| {
                s.listening = addr.to_string();
                s.port_error = None;
            });
            Some(l)
        }
        Err(e) => {
            let error = Some(PortError { port, errno: e.raw_os_error().unwrap_or_default() });
            let new = status.send_if_modified(|s| {
                let new = s.port_error != error;
                s.port_error = error;
                new
            });
            if new {
                log::error!("cannot listen on port {port}: {e}");
            }
            None
        }
    }
}

async fn accept(listener: Option<&TcpListener>) -> io::Result<(TcpStream, SocketAddr)> {
    match listener {
        Some(l) => l.accept().await,
        None => std::future::pending().await,
    }
}
