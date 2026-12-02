//! Icecast 2 / Liquidsoap harbor source client: handshake over raw TCP (optional rustls),
//! metadata updates and listener polling over HTTP (reqwest).

use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rustls_platform_verifier::ConfigVerifierExt;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::TlsConnector;

use super::{StreamConfig, StreamEvent, StreamEvents, StreamFormat};

pub(crate) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

pub(crate) enum Fail {
    /// Network trouble: reconnect with backoff.
    Retry(String),
    /// Retrying cannot help (wrong password, bad config): back to idle.
    Fatal(String),
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects and completes the source handshake, trying the kind's preferred method first.
pub(crate) async fn open(cfg: &StreamConfig, password: &str) -> Result<Box<dyn Io>, Fail> {
    let order = if cfg.kind.harbor() { ["SOURCE", "PUT"] } else { ["PUT", "SOURCE"] };
    let mut last = String::new();
    for method in order {
        let mut io = dial(cfg).await?;
        if let Err(e) = io.write_all(request(cfg, password, method).as_bytes()).await {
            last = format!("{method}: {e}");
            continue;
        }
        match timeout(RESPONSE_TIMEOUT, status(&mut io)).await {
            Ok(Ok(100 | 200..=299)) => return Ok(io),
            Ok(Ok(401)) => {
                return Err(Fail::Fatal(format!(
                    "{}: 401 Unauthorized, check the user and password",
                    cfg.place()
                )))
            }
            Ok(Ok(code)) => last = format!("{method} refused with HTTP {code}"),
            Ok(Err(e)) => last = format!("{method}: {e}"),
            Err(_) => last = format!("{method}: no response"),
        }
    }
    Err(Fail::Retry(format!("{}: {last}", cfg.place())))
}

async fn dial(cfg: &StreamConfig) -> Result<Box<dyn Io>, Fail> {
    let retry = |what: String| Fail::Retry(format!("{}: {what}", cfg.place()));
    let tcp = timeout(CONNECT_TIMEOUT, TcpStream::connect((cfg.host.as_str(), cfg.port)))
        .await
        .map_err(|_| retry("connect timed out".into()))?
        .map_err(|e| retry(format!("connect failed: {e}")))?;
    let _ = tcp.set_nodelay(true);
    if !cfg.tls {
        return Ok(Box::new(tcp));
    }
    let config = ClientConfig::with_platform_verifier().map_err(|e| Fail::Fatal(format!("TLS setup failed: {e}")))?;
    let name = ServerName::try_from(cfg.host.clone()).map_err(|_| Fail::Fatal(format!("invalid TLS host name {}", cfg.host)))?;
    let tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(|e| retry(format!("TLS handshake failed: {e}")))?;
    Ok(Box::new(tls))
}

/// Header values come from the user: no CR/LF smuggling.
fn clean(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

fn request(cfg: &StreamConfig, password: &str, method: &str) -> String {
    let mount = clean(&cfg.mount()).replace(' ', "%20");
    let auth = base64::engine::general_purpose::STANDARD.encode(format!("{}:{password}", cfg.user()));
    let content_type = match cfg.format {
        StreamFormat::Mp3 => "audio/mpeg",
        StreamFormat::Opus => "application/ogg",
    };
    let version = if method == "PUT" { "HTTP/1.1" } else { "HTTP/1.0" };
    let mut r = format!(
        "{method} {mount} {version}\r\n\
         Host: {}:{}\r\n\
         Authorization: Basic {auth}\r\n\
         User-Agent: PadVibe\r\n\
         Content-Type: {content_type}\r\n\
         ice-name: {}\r\n\
         ice-description: {}\r\n\
         ice-genre: {}\r\n\
         ice-public: {}\r\n\
         ice-audio-info: ice-samplerate={};ice-bitrate={};ice-channels={}\r\n",
        clean(&cfg.host),
        cfg.port,
        clean(&cfg.name),
        clean(&cfg.description),
        clean(&cfg.genre),
        u8::from(cfg.public),
        cfg.stream_rate(),
        cfg.bitrate,
        cfg.channels,
    );
    if method == "PUT" {
        r.push_str("Expect: 100-continue\r\n");
    }
    r.push_str("\r\n");
    r
}

/// Reads one response head byte by byte (so no stream data is consumed) and returns its status code.
async fn status(io: &mut Box<dyn Io>) -> Result<u16, String> {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") && !head.ends_with(b"\n\n") {
        if io.read(&mut b).await.map_err(|e| e.to_string())? == 0 || head.len() > 8192 {
            return Err("connection closed without a response".into());
        }
        head.push(b[0]);
    }
    let line = String::from_utf8_lossy(&head);
    // "HTTP/1.0 200 OK" or the old "ICY 200 OK".
    line.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or_else(|| "malformed response".to_string())
}

/// Out-of-band HTTP calls made while live. All best effort: failures are dropped.
pub(crate) struct Meta {
    client: reqwest::Client,
    base: String,
    mount: String,
    user: String,
    password: String,
}

impl Meta {
    pub(crate) fn new(cfg: &StreamConfig, password: &str) -> Self {
        let scheme = if cfg.tls { "https" } else { "http" };
        Meta {
            client: reqwest::Client::builder().timeout(Duration::from_secs(10)).build().unwrap_or_default(),
            base: format!("{scheme}://{}:{}", cfg.host, cfg.port),
            mount: cfg.mount(),
            user: cfg.user().to_string(),
            password: password.to_string(),
        }
    }

    /// `/admin/metadata?mode=updinfo` with the source credentials (header, never the URL).
    pub(crate) fn title(&self, title: String) {
        if title.trim().is_empty() {
            return;
        }
        let url = format!(
            "{}/admin/metadata?mode=updinfo&mount={}&song={}",
            self.base,
            utf8_percent_encode(&self.mount, NON_ALPHANUMERIC),
            utf8_percent_encode(&title, NON_ALPHANUMERIC),
        );
        let req = self.client.get(url).basic_auth(&self.user, Some(&self.password));
        tokio::spawn(async move {
            if let Err(e) = req.send().await.and_then(|r| r.error_for_status()) {
                tracing::debug!("stream title update failed: {}", e.without_url());
            }
        });
    }

    pub(crate) fn listeners(&self, events: Arc<dyn StreamEvents>) {
        let req = self.client.get(format!("{}/status-json.xsl", self.base));
        let mount = self.mount.clone();
        tokio::spawn(async move {
            let json = async { req.send().await.ok()?.json::<serde_json::Value>().await.ok() };
            if let Some(n) = json.await.and_then(|v| listeners(&v, &mount)) {
                events.emit(StreamEvent::Listeners(n));
            }
        });
    }
}

fn listeners(v: &serde_json::Value, mount: &str) -> Option<u32> {
    let src = &v["icestats"]["source"];
    let all: Vec<&serde_json::Value> = match src {
        serde_json::Value::Array(a) => a.iter().collect(),
        serde_json::Value::Object(_) => vec![src],
        _ => return None,
    };
    let s = all.into_iter().find(|s| s["listenurl"].as_str().is_some_and(|u| u.ends_with(mount)))?;
    s["listeners"].as_u64().map(|n| n as u32)
}
