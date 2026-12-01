//! WebSocket byte transport for a [`FrameChannel`]: one binary message per
//! MessagePack-encoded frame.

use crate::session::FrameChannel;
use futures::{SinkExt, StreamExt};
use h2hc_protocol::{codec, ErrorKind, Frame, ProtocolError};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// Bytes moved over a connection, counted at the WebSocket layer.
#[derive(Debug, Default)]
pub struct WsCounters {
    pub bytes_sent: std::sync::atomic::AtomicU64,
    pub bytes_received: std::sync::atomic::AtomicU64,
    pub connects: std::sync::atomic::AtomicU64,
}

type WebSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Connect to a linker's conductor endpoint, e.g. `ws://127.0.0.1:8090/conductor/v1`.
pub async fn connect(
    url: &str,
    counters: std::sync::Arc<WsCounters>,
) -> Result<FrameChannel, ProtocolError> {
    let result = tokio_tungstenite::connect_async_with_config(url, None, true).await;
    attach(url, counters, result.map(|(ws, _)| ws))
}

/// Verify the gateway's certificate and hostname using public roots or an
/// explicitly configured private fixture CA.
#[cfg(feature = "verified-wss")]
pub async fn connect_verified(
    url: &str,
    counters: std::sync::Arc<WsCounters>,
    trust_anchor: Option<&[u8]>,
) -> Result<FrameChannel, ProtocolError> {
    use std::sync::Arc;
    use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

    if !url.starts_with("wss://") {
        return Err(ProtocolError::new(
            ErrorKind::Rejected,
            "verified gateway requires WSS",
        ));
    }
    let mut roots = rustls::RootCertStore::empty();
    if let Some(certificate) = trust_anchor {
        roots
            .add(rustls::pki_types::CertificateDer::from(certificate))
            .map_err(|e| ProtocolError::malformed(format!("invalid gateway trust anchor: {e}")))?;
    } else {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| ProtocolError::new(ErrorKind::Internal, e.to_string()))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let limits = WebSocketConfig::default()
        .max_message_size(Some(4 * 1024 * 1024))
        .max_frame_size(Some(4 * 1024 * 1024));
    let result = tokio_tungstenite::connect_async_tls_with_config(
        url,
        Some(limits),
        true,
        Some(tokio_tungstenite::Connector::Rustls(Arc::new(config))),
    )
    .await;
    attach(url, counters, result.map(|(ws, _)| ws))
}

fn attach(
    url: &str,
    counters: std::sync::Arc<WsCounters>,
    result: Result<WebSocket, tokio_tungstenite::tungstenite::Error>,
) -> Result<FrameChannel, ProtocolError> {
    use std::sync::atomic::Ordering::Relaxed;
    let ws = result.map_err(|e| {
        ProtocolError::new(ErrorKind::ConnectionClosed, format!("connect {url}: {e}"))
    })?;
    counters.connects.fetch_add(1, Relaxed);
    let (mut sink, mut stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Frame>(256);
    let (in_tx, in_rx) = mpsc::channel::<Frame>(256);

    let sent = counters.clone();
    tokio::spawn(async move {
        while let Some(frame) = out_rx.recv().await {
            let bytes = match codec::encode(&frame) {
                Ok(b) => b,
                Err(err) => {
                    tracing::warn!(?err, "dropping frame that cannot be encoded");
                    continue;
                }
            };
            sent.bytes_sent.fetch_add(bytes.len() as u64, Relaxed);
            if sink.send(Message::Binary(bytes.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    tokio::spawn(async move {
        while let Some(msg) = stream.next().await {
            let bytes = match msg {
                Ok(Message::Binary(b)) => b,
                Ok(Message::Close(_)) | Err(_) => break,
                Ok(_) => continue,
            };
            counters
                .bytes_received
                .fetch_add(bytes.len() as u64, Relaxed);
            match codec::decode(&bytes) {
                Ok(frame) => {
                    if in_tx.send(frame).await.is_err() {
                        break;
                    }
                }
                Err(err) => tracing::warn!(?err, "dropping undecodable frame from linker"),
            }
        }
    });

    Ok(FrameChannel {
        tx: out_tx,
        rx: in_rx,
    })
}
