//! A browser WebSocket as a byte stream (tokio's AsyncRead/AsyncWrite).

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use futures::channel::{mpsc, oneshot};
use futures::StreamExt;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use wasm_bindgen::prelude::*;
use web_sys::{BinaryType, CloseEvent, Event, MessageEvent, WebSocket};

/// Wraps a value that is only ever used on the page's single thread.
/// WebAssembly here has no threads, so the `Send` bound russh and tokio-rustls
/// ask for cannot be broken.
pub(crate) struct OneThread<T>(pub(crate) T);
// SAFETY: wasm32-unknown-unknown without atomics runs on one thread.
unsafe impl<T> Send for OneThread<T> {}
unsafe impl<T> Sync for OneThread<T> {}

impl<T: AsyncRead + Unpin> AsyncRead for OneThread<T> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, out)
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for OneThread<T> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

type Message = io::Result<Vec<u8>>;

struct Inner {
    ws: WebSocket,
    incoming: mpsc::UnboundedReceiver<Message>,
    buf: Vec<u8>,
    pos: usize,
    _handlers: [Closure<dyn FnMut(JsValue)>; 3],
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        self.ws.set_onerror(None);
        let _ = self.ws.close();
    }
}

pub(crate) struct WsStream(OneThread<Inner>);

impl WsStream {
    /// Open `url` offering `protocols`; resolves once the server accepted.
    pub(crate) async fn connect(url: &str, protocols: &[&str]) -> io::Result<Self> {
        let list = js_sys::Array::new();
        for protocol in protocols {
            list.push(&JsValue::from_str(protocol));
        }
        let ws = WebSocket::new_with_str_sequence(url, &list).map_err(|_| io::Error::other("invalid hub address"))?;
        ws.set_binary_type(BinaryType::Arraybuffer);
        let (tx, incoming) = mpsc::unbounded::<Message>();
        let (opened_tx, opened) = oneshot::channel::<bool>();
        let opened_tx = std::rc::Rc::new(std::cell::RefCell::new(Some(opened_tx)));

        let data = tx.clone();
        let on_message = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
            let event: MessageEvent = event.unchecked_into();
            if let Ok(buffer) = event.data().dyn_into::<js_sys::ArrayBuffer>() {
                let _ = data.unbounded_send(Ok(js_sys::Uint8Array::new(&buffer).to_vec()));
            }
        });
        let closed = tx.clone();
        let close_open = opened_tx.clone();
        let on_close = Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
            let event: CloseEvent = event.unchecked_into();
            if let Some(tx) = close_open.borrow_mut().take() {
                let _ = tx.send(false);
            }
            if event.code() != 1000 && event.code() != 1005 {
                let _ = closed.unbounded_send(Err(io::Error::new(
                    io::ErrorKind::ConnectionAborted,
                    format!("the hub closed the connection ({})", event.code()),
                )));
            }
            closed.close_channel();
        });
        let error_open = opened_tx.clone();
        let on_error = Closure::<dyn FnMut(JsValue)>::new(move |_: JsValue| {
            if let Some(tx) = error_open.borrow_mut().take() {
                let _ = tx.send(false);
            }
        });
        let open_ok = opened_tx.clone();
        let on_open = Closure::once(move |_: Event| {
            if let Some(tx) = open_ok.borrow_mut().take() {
                let _ = tx.send(true);
            }
        });
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        ws.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        let ok = opened.await.unwrap_or(false);
        ws.set_onopen(None);
        drop(on_open);
        let inner = Inner { ws, incoming, buf: Vec::new(), pos: 0, _handlers: [on_message, on_close, on_error] };
        if !ok {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "the hub refused the connection (the agent may be offline, or the pass was used)",
            ));
        }
        Ok(Self(OneThread(inner)))
    }
}

impl AsyncRead for WsStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, out: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let inner = &mut self.0 .0;
        while inner.pos >= inner.buf.len() {
            match inner.incoming.poll_next_unpin(cx) {
                Poll::Ready(Some(Ok(data))) => {
                    inner.buf = data;
                    inner.pos = 0;
                }
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Err(e)),
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
        let n = out.remaining().min(inner.buf.len() - inner.pos);
        out.put_slice(&inner.buf[inner.pos..inner.pos + n]);
        inner.pos += n;
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for WsStream {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        let ws = &self.0 .0.ws;
        if ws.ready_state() != WebSocket::OPEN {
            return Poll::Ready(Err(io::Error::new(io::ErrorKind::BrokenPipe, "the connection is closed")));
        }
        ws.send_with_u8_array(data)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the connection is closed"))?;
        Poll::Ready(Ok(data.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        let _ = self.0 .0.ws.close();
        Poll::Ready(Ok(()))
    }
}
