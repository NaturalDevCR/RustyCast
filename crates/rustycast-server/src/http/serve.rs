use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};
use std::time::Duration;

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Sleep, sleep};

use super::router;
use crate::app::App;

/// A listener that disappears without a goodbye, like a phone that leaves the Wi-Fi, would
/// otherwise count as connected for a long time.
const WRITE_TIMEOUT: Duration = Duration::from_secs(45);

struct Connections(TcpListener);

struct Guarded {
    stream: TcpStream,
    stuck: Option<Pin<Box<Sleep>>>,
}

impl Listener for Connections {
    type Io = Guarded;
    type Addr = Peer;

    async fn accept(&mut self) -> (Guarded, Peer) {
        loop {
            match self.0.accept().await {
                Ok((stream, address)) => {
                    let _ = stream.set_nodelay(true);
                    return (Guarded { stream, stuck: None }, Peer(address));
                }
                Err(e) => {
                    // Usually too many open files, which passes.
                    tracing::warn!("accepting a connection: {e}");
                    sleep(Duration::from_millis(200)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Peer> {
        self.0.local_addr().map(Peer)
    }
}

/// Address of whoever is connected directly, which may be a proxy.
#[derive(Clone, Copy, Debug)]
pub struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, Connections>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Connections>) -> Self {
        *stream.remote_addr()
    }
}

impl Guarded {
    fn watch<T>(
        &mut self,
        cx: &mut Context<'_>,
        result: Poll<io::Result<T>>,
    ) -> Poll<io::Result<T>> {
        if result.is_ready() {
            self.stuck = None;
            return result;
        }
        let timer = self.stuck.get_or_insert_with(|| Box::pin(sleep(WRITE_TIMEOUT)));
        match timer.as_mut().poll(cx) {
            Poll::Ready(()) => Poll::Ready(Err(io::ErrorKind::TimedOut.into())),
            Poll::Pending => Poll::Pending,
        }
    }
}

impl AsyncRead for Guarded {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Guarded {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write(cx, buf);
        self.watch(cx, result)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.stream).poll_write_vectored(cx, bufs);
        self.watch(cx, result)
    }

    fn is_write_vectored(&self) -> bool {
        self.stream.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Answers requests until `stop` completes, then ends all stations and connections.
pub async fn serve(
    app: Arc<App>,
    listener: TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    let service = router(app.clone()).into_make_service_with_connect_info::<Peer>();
    let (stopped, wait) = tokio::sync::oneshot::channel::<()>();
    let (begin, begun) = tokio::sync::oneshot::channel::<()>();
    let stopping = app.clone();
    let server = axum::serve(Connections(listener), service).with_graceful_shutdown(async move {
        stop.await;
        stopping.stopping.store(true, Ordering::Release);
        stopping.scan.notify();
        stopping.analyze.notify();
        stopping.deep_signal.notify();
        let _ = begin.send(());
        let lives = stopping.lives();
        // Streams end with their station.
        let _ = tokio::task::spawn_blocking(move || lives.iter().for_each(|l| l.stop())).await;
        let _ = stopped.send(());
    });
    let connections = async {
        tokio::select! {
            result = async { server.await } => result,
            // Idle connections must not hold up a restart.
            _ = async { let _ = wait.await; sleep(Duration::from_secs(3)).await } => Ok(()),
        }
    };
    // At the same time, so that both together take no longer than the slower one.
    let module = async {
        if begun.await.is_ok() {
            let limit = Duration::from_secs(5);
            tokio::join!(
                app.downloads.finish(limit),
                app.splits.finish(limit),
                crate::library::deep::finish(&app, limit)
            );
        }
    };
    tokio::join!(connections, module).0
}
