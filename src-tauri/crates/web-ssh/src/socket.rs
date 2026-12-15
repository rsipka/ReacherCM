//! A websocket on an HTTPS server (a Proxmox console's, say), as a plain
//! byte stream: each write goes out as one binary message, and messages
//! read come back to back. Opened on a connection of its own, with the
//! same certificate check as the server's API (see [`crate::https`]).

use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use futures::channel::mpsc;
use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use wasm_bindgen_futures::spawn_local;

use crate::https::{Https, HttpsError};
use crate::tcp::Keep;
use crate::timer::{sleep, timeout};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const PING_EVERY: Duration = Duration::from_secs(30);

/// How a link keeps itself alive.
#[derive(Debug, Clone)]
pub(crate) enum Keepalive {
    /// A websocket ping.
    Ping,
    /// A message of the server's own protocol.
    Message(Vec<u8>),
}

enum Out {
    Data(Vec<u8>),
    Close,
}

/// An open websocket as a byte stream.
pub(crate) struct WsLink {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
    tx: mpsc::UnboundedSender<Out>,
}

impl AsyncRead for WsLink {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        loop {
            if self.pos < self.buf.len() {
                let n = (self.buf.len() - self.pos).min(out.remaining());
                let start = self.pos;
                out.put_slice(&self.buf[start..start + n]);
                self.pos += n;
                return Poll::Ready(Ok(()));
            }
            match self.rx.poll_next_unpin(cx) {
                Poll::Ready(Some(data)) => {
                    self.buf = data;
                    self.pos = 0;
                }
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl AsyncWrite for WsLink {
    fn poll_write(self: Pin<&mut Self>, _cx: &mut Context<'_>, data: &[u8]) -> Poll<std::io::Result<usize>> {
        match self.tx.unbounded_send(Out::Data(data.to_vec())) {
            Ok(()) => Poll::Ready(Ok(data.len())),
            Err(_) => Poll::Ready(Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the console connection closed"))),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let _ = self.tx.unbounded_send(Out::Close);
        Poll::Ready(Ok(()))
    }
}

impl Drop for WsLink {
    fn drop(&mut self) {
        let _ = self.tx.unbounded_send(Out::Close);
    }
}

/// Why a websocket did not open.
#[derive(Debug)]
pub(crate) enum OpenError {
    Https(HttpsError),
    /// The server answered the upgrade with this status.
    Status(u16),
    Other(String),
}

/// Open a websocket at `target` (path and query) with `headers`; the link
/// keeps `keep` (what the connection runs through) while it is open.
pub(crate) async fn open(https: &Https, target: &str, headers: &[(&str, String)], keepalive: Keepalive) -> Result<(WsLink, Keep), OpenError> {
    let (tls, keep) = https.dial().await.map_err(OpenError::Https)?;
    let scheme = if https.plain() { "ws" } else { "wss" };
    let mut req = format!("{scheme}://{}{target}", https.authority())
        .into_client_request()
        .map_err(|e| OpenError::Other(e.to_string()))?;
    for (k, v) in headers {
        let name: tokio_tungstenite::tungstenite::http::HeaderName = k.parse().map_err(|_| OpenError::Other(format!("bad header {k}")))?;
        req.headers_mut().insert(name, v.parse().map_err(|_| OpenError::Other(format!("bad header {k}")))?);
    }
    let (ws, _) = timeout(CONNECT_TIMEOUT, tokio_tungstenite::client_async(req, tls))
        .await
        .ok_or(OpenError::Https(HttpsError::Timeout))?
        .map_err(|e| match e {
            tokio_tungstenite::tungstenite::Error::Http(r) => OpenError::Status(r.status().as_u16()),
            other => OpenError::Other(other.to_string()),
        })?;

    let (to_reader, rx) = mpsc::channel::<Vec<u8>>(256);
    let (tx, from_writer) = mpsc::unbounded::<Out>();
    spawn_local(async move {
        enum Event {
            In(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
            Out(Option<Out>),
            Tick,
        }
        let (mut sink, stream) = ws.split();
        let mut to_reader = to_reader;
        let incoming = stream.map(|m| Event::In(Some(m))).chain(futures::stream::once(async { Event::In(None) }));
        let outgoing = from_writer.map(|o| Event::Out(Some(o))).chain(futures::stream::once(async { Event::Out(None) }));
        let ticks = futures::stream::unfold((), |_| async {
            sleep(PING_EVERY).await;
            Some((Event::Tick, ()))
        });
        let mut events = std::pin::pin!(futures::stream::select(futures::stream::select(incoming, outgoing), ticks));
        while let Some(event) = events.next().await {
            match event {
                Event::In(Some(Ok(Message::Binary(b)))) => {
                    if to_reader.send(b.to_vec()).await.is_err() {
                        break;
                    }
                }
                Event::In(Some(Ok(Message::Text(t)))) => {
                    if to_reader.send(t.as_bytes().to_vec()).await.is_err() {
                        break;
                    }
                }
                Event::In(Some(Ok(Message::Close(_)))) | Event::In(Some(Err(_))) | Event::In(None) => break,
                Event::In(Some(Ok(_))) => {}
                Event::Out(Some(Out::Data(d))) => {
                    if sink.send(Message::binary(d)).await.is_err() {
                        break;
                    }
                }
                Event::Out(Some(Out::Close)) | Event::Out(None) => {
                    let _ = sink.send(Message::Close(None)).await;
                    break;
                }
                Event::Tick => {
                    let m = match &keepalive {
                        Keepalive::Ping => Message::Ping(Vec::new().into()),
                        Keepalive::Message(m) => Message::binary(m.clone()),
                    };
                    if sink.send(m).await.is_err() {
                        break;
                    }
                }
            }
        }
        // The reader sees the end of the stream.
        to_reader.close_channel();
    });
    Ok((WsLink { rx, buf: Vec::new(), pos: 0, tx }, keep))
}
