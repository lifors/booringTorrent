use crate::{bencode, limits, metainfo::Hash, network::NetworkPolicy};
use anyhow::{Context, Result, bail, ensure};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};
use tokio::{net::UdpSocket, time::timeout};
use url::Url;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    None,
    Started,
    Completed,
    Stopped,
}

impl Event {
    fn name(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Started => "started",
            Self::Completed => "completed",
            Self::Stopped => "stopped",
        }
    }

    fn code(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Completed => 1,
            Self::Started => 2,
            Self::Stopped => 3,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Announce {
    pub hash: Hash,
    pub peer_id: Hash,
    pub port: u16,
    pub downloaded: u64,
    pub uploaded: u64,
    pub left: u64,
    pub event: Event,
}

pub(crate) struct Reply {
    pub peers: Vec<SocketAddr>,
    pub interval: Duration,
    pub seeders: Option<u64>,
    pub leechers: Option<u64>,
    pub completed: Option<u64>,
}

pub(crate) async fn announce(
    client: &reqwest::Client,
    url: &Url,
    params: Announce,
    network: NetworkPolicy,
) -> Result<Reply> {
    network.check_url(url)?;
    let _connection = limits::CONNECTIONS.acquire().await?;
    if url.scheme() == "udp" {
        udp(url, params, network).await
    } else {
        http(client, url, params).await
    }
}

async fn http(client: &reqwest::Client, url: &Url, p: Announce) -> Result<Reply> {
    let mut url = url.clone();
    let mut query = url
        .query()
        .filter(|q| !q.is_empty())
        .map(|q| format!("{q}&"))
        .unwrap_or_default();
    query.push_str(&format!(
        "info_hash={}&peer_id={}&port={}&uploaded={}&downloaded={}&left={}&compact=1&numwant=80",
        escaped(&p.hash),
        escaped(&p.peer_id),
        p.port,
        p.uploaded,
        p.downloaded,
        p.left
    ));
    if p.event != Event::None {
        query.push_str("&event=");
        query.push_str(p.event.name());
    }
    url.set_query(Some(&query));
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?
        .error_for_status()
        .map_err(reqwest::Error::without_url)?;
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        ensure!(
            data.len() + chunk.len() <= 1024 * 1024,
            "ответ трекера слишком большой"
        );
        data.extend_from_slice(&chunk);
    }
    let root = bencode::parse(&data)?;
    root.dict()?;
    if let Some(error) = root.get(b"failure reason") {
        bail!("трекер: {}", error.string()?);
    }
    let mut peers = Vec::new();
    if let Some(node) = root.get(b"peers") {
        if let Ok(bytes) = node.bytes() {
            peers.extend(compact(bytes, false));
        } else {
            for entry in node.list()?.iter().take(256) {
                let address = (|| {
                    Some(SocketAddr::new(
                        entry.get(b"ip")?.string().ok()?.parse().ok()?,
                        u16::try_from(entry.get(b"port")?.int().ok()?).ok()?,
                    ))
                })();
                peers.extend(address.filter(|addr| addr.port() != 0));
            }
        }
    }
    if let Some(node) = root.get(b"peers6") {
        peers.extend(compact(node.bytes()?, true));
    }
    let interval = root
        .get(b"interval")
        .and_then(|node| node.int().ok())
        .unwrap_or(300);
    let minimum = root
        .get(b"min interval")
        .and_then(|node| node.int().ok())
        .unwrap_or(0);
    let count = |key: &[u8]| {
        root.get(key)
            .and_then(|node| u64::try_from(node.int().ok()?).ok())
    };
    Ok(Reply {
        peers,
        interval: Duration::from_secs(interval.max(minimum).max(15) as u64)
            .min(Duration::from_secs(86_400)),
        seeders: count(b"complete"),
        leechers: count(b"incomplete"),
        completed: count(b"downloaded"),
    })
}

fn escaped(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("%{byte:02X}")).collect()
}

pub(crate) fn compact(bytes: &[u8], ipv6: bool) -> impl Iterator<Item = SocketAddr> + '_ {
    bytes
        .chunks_exact(if ipv6 { 18 } else { 6 })
        .filter_map(move |entry| {
            let (ip, port) = entry.split_at(entry.len() - 2);
            let ip = if ipv6 {
                IpAddr::from(Ipv6Addr::from(<[u8; 16]>::try_from(ip).unwrap()))
            } else {
                IpAddr::from(Ipv4Addr::from(<[u8; 4]>::try_from(ip).unwrap()))
            };
            let port = u16::from_be_bytes(port.try_into().unwrap());
            (port != 0 && !ip.is_unspecified() && !ip.is_multicast())
                .then_some(SocketAddr::new(ip, port))
        })
        .take(256)
}

async fn udp(url: &Url, p: Announce, network: NetworkPolicy) -> Result<Reply> {
    let host = url
        .host_str()
        .context("UDP-трекер без имени")?
        .trim_matches(['[', ']']);
    let port = url.port().context("UDP-трекер без порта")?;
    let addresses = network.resolve(host, port).await?;
    let address = addresses
        .iter()
        .find(|addr| addr.is_ipv4())
        .copied()
        .or_else(|| addresses.first().copied())
        .context("адрес UDP-трекера не найден")?;
    let socket = UdpSocket::bind(if address.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    })
    .await?;
    socket.connect(address).await?;
    let tx = rand::random::<u32>();
    let mut request = Vec::with_capacity(98);
    request.extend_from_slice(&0x0417_2710_1980u64.to_be_bytes());
    request.extend_from_slice(&0u32.to_be_bytes());
    request.extend_from_slice(&tx.to_be_bytes());
    let mut buffer = [0; 8192];
    let response = exchange(&socket, &request, 0, tx, &mut buffer).await?;
    ensure!(response.len() >= 16, "неполный UDP connect");
    let connection = <[u8; 8]>::try_from(&response[8..16]).unwrap();
    let tx = rand::random::<u32>();
    request.clear();
    request.extend_from_slice(&connection);
    request.extend_from_slice(&1u32.to_be_bytes());
    request.extend_from_slice(&tx.to_be_bytes());
    request.extend_from_slice(&p.hash);
    request.extend_from_slice(&p.peer_id);
    request.extend_from_slice(&p.downloaded.to_be_bytes());
    request.extend_from_slice(&p.left.to_be_bytes());
    request.extend_from_slice(&p.uploaded.to_be_bytes());
    request.extend_from_slice(&p.event.code().to_be_bytes());
    request.extend_from_slice(&0u32.to_be_bytes());
    request
        .extend_from_slice(&u32::from_be_bytes(p.peer_id[16..].try_into().unwrap()).to_be_bytes());
    request.extend_from_slice(&80u32.to_be_bytes());
    request.extend_from_slice(&p.port.to_be_bytes());
    let response = exchange(&socket, &request, 1, tx, &mut buffer).await?;
    ensure!(response.len() >= 20, "неполный UDP announce");
    let interval = u32::from_be_bytes(response[8..12].try_into().unwrap()).clamp(15, 86_400);
    Ok(Reply {
        interval: Duration::from_secs(interval.into()),
        peers: compact(&response[20..], address.is_ipv6()).collect(),
        seeders: Some(u64::from(u32::from_be_bytes(
            response[16..20].try_into().unwrap(),
        ))),
        leechers: Some(u64::from(u32::from_be_bytes(
            response[12..16].try_into().unwrap(),
        ))),
        completed: None,
    })
}

async fn exchange<'a>(
    socket: &UdpSocket,
    request: &[u8],
    action: u32,
    tx: u32,
    buffer: &'a mut [u8],
) -> Result<&'a [u8]> {
    for seconds in [4, 8] {
        socket.send(request).await?;
        let received = timeout(Duration::from_secs(seconds), async {
            loop {
                let size = socket.recv(buffer).await?;
                if size >= 8 && buffer[4..8] == tx.to_be_bytes() {
                    return Ok::<_, std::io::Error>(size);
                }
            }
        })
        .await;
        if let Ok(size) = received {
            let size = size?;
            let kind = u32::from_be_bytes(buffer[..4].try_into().unwrap());
            if kind == 3 {
                bail!("UDP-трекер: {}", String::from_utf8_lossy(&buffer[8..size]));
            }
            ensure!(kind == action, "неожиданный ответ UDP-трекера");
            return Ok(&buffer[..size]);
        }
    }
    bail!("UDP-трекер не ответил")
}
