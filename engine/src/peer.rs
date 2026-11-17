use crate::{
    LogLevel, bencode, limits,
    metainfo::{Hash, MAX_META, sha1},
    network::NetworkPolicy,
    session::{Reservation, Swarm},
    telemetry::PeerMetrics,
};
use anyhow::{Context, Result, bail, ensure};
use bytes::{Bytes, BytesMut};
use futures_util::{SinkExt, StreamExt};
use std::{
    collections::BTreeMap,
    io,
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    task::JoinSet,
    time::{Instant, timeout},
};
use tokio_util::codec::{Framed, LengthDelimitedCodec};

const PROTOCOL: &[u8] = b"\x13BitTorrent protocol";
const BLOCK: usize = 16 * 1024;
const META_ID: u8 = 1;
const DEFAULT_REQUESTS: usize = 32;
const MAX_REQUESTS: usize = 128;

struct Peer {
    frames: Framed<TcpStream, LengthDelimitedCodec>,
    extension: bool,
    _connection: tokio::sync::SemaphorePermit<'static>,
}

impl Peer {
    async fn connect(
        address: SocketAddr,
        hash: Hash,
        id: Hash,
        network: NetworkPolicy,
    ) -> Result<Self> {
        network.check(address)?;
        let permit = limits::CONNECTIONS.acquire().await?;
        let stream = timeout(Duration::from_secs(5), TcpStream::connect(address))
            .await
            .context("TCP-подключение")?
            .context("TCP-подключение")?;
        Self::handshake(stream, hash, id, false, permit).await
    }

    async fn handshake(
        mut stream: TcpStream,
        hash: Hash,
        id: Hash,
        incoming: bool,
        permit: tokio::sync::SemaphorePermit<'static>,
    ) -> Result<Self> {
        stream.set_nodelay(true)?;
        let mut hello = [0u8; 68];
        hello[..20].copy_from_slice(PROTOCOL);
        hello[25] = 0x10;
        hello[28..48].copy_from_slice(&hash);
        hello[48..68].copy_from_slice(&id);
        let mut reply = [0u8; 68];
        timeout(Duration::from_secs(6), async {
            if !incoming {
                stream.write_all(&hello).await?;
            }
            stream.read_exact(&mut reply).await?;
            ensure!(
                &reply[..20] == PROTOCOL && reply[28..48] == hash && reply[48..] != id,
                "неподходящее рукопожатие BitTorrent"
            );
            if incoming {
                stream.write_all(&hello).await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("Приветствие BitTorrent")?
        .context("Приветствие BitTorrent")?;
        let frames = LengthDelimitedCodec::builder()
            .max_frame_length(256 * 1024)
            .new_framed(stream);
        Ok(Self {
            frames,
            extension: reply[25] & 0x10 != 0,
            _connection: permit,
        })
    }

    async fn send(&mut self, bytes: Vec<u8>) -> Result<()> {
        timeout(
            Duration::from_secs(10),
            self.frames.send(Bytes::from(bytes)),
        )
        .await
        .context("Отправка сообщения пиру")?
        .context("Отправка сообщения пиру")?;
        Ok(())
    }

    async fn send_requests(&mut self, requests: Vec<Bytes>) -> Result<()> {
        if !requests.is_empty() {
            timeout(Duration::from_secs(10), async {
                for request in requests {
                    self.frames.feed(request).await?;
                }
                SinkExt::<Bytes>::flush(&mut self.frames).await
            })
            .await
            .context("Отправка запросов блоков")?
            .context("Отправка запросов блоков")?;
        }
        Ok(())
    }

    async fn receive(&mut self) -> Result<BytesMut> {
        self.frames
            .next()
            .await
            .context("пир отключился")?
            .context("ошибка чтения сообщения")
    }

    async fn extensions(&mut self, size: Option<usize>) -> Result<()> {
        let mut hello = b"\x14\x00d1:md11:ut_metadatai1ee".to_vec();
        if let Some(size) = size {
            hello.extend_from_slice(format!("13:metadata_sizei{size}e").as_bytes());
        }
        hello.extend_from_slice(b"4:reqqi128e1:v13:BoringTorrent");
        hello.push(b'e');
        self.send(hello).await
    }
}

pub(crate) async fn fetch_metadata(
    address: SocketAddr,
    hash: Hash,
    id: Hash,
    network: NetworkPolicy,
) -> Result<Vec<u8>> {
    timeout(Duration::from_secs(45), async {
        let mut peer = Peer::connect(address, hash, id, network).await?;
        ensure!(peer.extension, "пир не поддерживает расширения");
        peer.extensions(None).await?;
        let (remote_id, size) = loop {
            let msg = peer.receive().await?;
            if let Some(data) = msg.strip_prefix(&[20, 0]) {
                let hello = bencode::parse(data)?;
                let remote_id = extension_id(&hello).context("пир не предлагает ut_metadata")?;
                let size = usize::try_from(hello.require(b"metadata_size")?.int()?)?;
                ensure!(
                    (1..=MAX_META).contains(&size),
                    "недопустимый размер метаданных"
                );
                break (remote_id, size);
            }
        };
        let mut data = Vec::with_capacity(size);
        for piece in 0..size.div_ceil(BLOCK) {
            peer.send(metadata_message(remote_id, 0, piece, None, &[]))
                .await?;
            loop {
                let msg = peer.receive().await?;
                let Some(body) = msg.strip_prefix(&[20, META_ID]) else {
                    continue;
                };
                let header = bencode::prefix(body)?;
                if header.require(b"piece")?.int()? != piece as i64 {
                    continue;
                }
                match header.require(b"msg_type")?.int()? {
                    1 => {
                        let block = &body[header.span.end..];
                        ensure!(
                            header.require(b"total_size")?.int()? == size as i64
                                && block.len() == (size - data.len()).min(BLOCK),
                            "некорректный блок метаданных"
                        );
                        data.extend_from_slice(block);
                        break;
                    }
                    2 => bail!("пир отклонил запрос метаданных"),
                    _ => {}
                }
            }
        }
        ensure!(
            sha1(&data) == hash,
            "SHA-1 метаданных не совпадает с magnet"
        );
        Ok(data)
    })
    .await?
}

fn extension_id(hello: &bencode::Node<'_>) -> Option<u8> {
    u8::try_from(hello.get(b"m")?.get(b"ut_metadata")?.int().ok()?)
        .ok()
        .filter(|&id| id != 0)
}

fn metadata_message(id: u8, kind: u8, piece: usize, size: Option<usize>, data: &[u8]) -> Vec<u8> {
    let mut message = vec![20, id];
    message.extend_from_slice(format!("d8:msg_typei{kind}e5:piecei{piece}e").as_bytes());
    if let Some(size) = size {
        message.extend_from_slice(format!("10:total_sizei{size}e").as_bytes());
    }
    message.push(b'e');
    message.extend_from_slice(data);
    message
}

pub(crate) fn describe_error(error: &anyhow::Error) -> String {
    let kind = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<io::Error>().map(io::Error::kind));
    let reason = match kind {
        Some(io::ErrorKind::ConnectionRefused) => Some("пир отклонил соединение"),
        Some(
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe,
        ) => Some("пир закрыл или оборвал соединение"),
        Some(io::ErrorKind::TimedOut) => Some("истекло время ожидания"),
        _ if error
            .chain()
            .any(|cause| cause.is::<tokio::time::error::Elapsed>()) =>
        {
            Some("истекло время ожидания")
        }
        _ => None,
    };
    reason.map_or_else(
        || format!("{error:#}"),
        |reason| format!("{reason} ({error:#})"),
    )
}

struct Connected<'a> {
    swarm: &'a Swarm,
    address: SocketAddr,
}

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        self.swarm.live_peers.lock().unwrap().remove(&self.address);
    }
}

pub(crate) async fn transfer(
    address: SocketAddr,
    stream: Option<TcpStream>,
    swarm: Arc<Swarm>,
) -> (bool, Result<()>) {
    let mut productive = false;
    let result = async {
        let incoming = stream.is_some();
        let peer = match stream {
            Some(stream) => {
                Peer::handshake(
                    stream,
                    swarm.meta.hash,
                    swarm.id,
                    true,
                    limits::CONNECTIONS.try_acquire()?,
                )
                .await?
            }
            None => Peer::connect(address, swarm.meta.hash, swarm.id, swarm.network).await?,
        };
        let metrics = Arc::new(PeerMetrics::new(address, incoming));
        swarm
            .live_peers
            .lock()
            .unwrap()
            .insert(address, metrics.clone());
        let _connected = Connected {
            swarm: &swarm,
            address,
        };
        swarm.journal.record(
            LogLevel::Info,
            format!("Пир {address} · соединение установлено"),
        );
        exchange(peer, &swarm, &metrics, &mut productive).await
    };
    let result = tokio::select! {
        _ = swarm.cancel.cancelled() => Ok(()),
        result = result => result,
    };
    (productive, result)
}

async fn exchange(
    mut peer: Peer,
    swarm: &Arc<Swarm>,
    metrics: &PeerMetrics,
    productive: &mut bool,
) -> Result<()> {
    let mut changes = swarm.changes.subscribe();
    let count = swarm.meta.pieces.len();
    let initial = swarm.bitfield();
    if initial.iter().any(|&byte| byte != 0) {
        let mut message = vec![5];
        message.extend_from_slice(&initial);
        peer.send(message).await?;
    }
    if peer.extension {
        peer.extensions(Some(swarm.meta.info.len())).await?;
    }
    let mut interest = !swarm.complete();
    if interest {
        peer.send(vec![2]).await?;
    }
    let mut remote = vec![false; count];
    let mut remote_pieces = 0;
    let mut remote_metadata = None;
    let mut choked = true;
    let mut unchoked = false;
    let mut downloads = BTreeMap::<usize, Download>::new();
    let mut commits = JoinSet::new();
    let mut request_limit = DEFAULT_REQUESTS;
    let buffer_limit = ((8 * 1024 * 1024) / swarm.meta.piece_length).clamp(2, MAX_REQUESTS);
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    let mut last_message = Instant::now();
    let mut last_keepalive = Instant::now();
    let mut last_payload = Instant::now();

    let transfer = async {
    loop {
        if interest && swarm.complete() {
            peer.send(vec![3]).await?;
            interest = false;
        }
        if interest && !choked {
            let inflight: usize = downloads.values().map(|download| download.inflight.len()).sum();
            let budget = request_limit.saturating_sub(inflight);
            if budget > 0 {
                let mut requests = Vec::new();
                for download in downloads.values_mut() {
                    download.request_blocks(&mut requests, budget);
                }
                while requests.len() < budget && downloads.len() + commits.len() < buffer_limit {
                    let Some(reservation) = swarm.reserve(&remote) else { break; };
                    let index = reservation.index;
                    let mut download = Download::new(reservation);
                    download.request_blocks(&mut requests, budget);
                    downloads.insert(index, download);
                }
                peer.send_requests(requests).await?;
            }
        }
        tokio::select! {
            _ = tick.tick() => {
                ensure!(last_message.elapsed() < Duration::from_secs(180), "пир не отвечает");
                ensure!(downloads.values().all(|download| download.last_block.elapsed() < Duration::from_secs(25)),
                    "пир не прислал запрошенный блок");
                ensure!(!interest || !swarm.alternatives.load(Ordering::Relaxed)
                    || last_payload.elapsed() < Duration::from_secs(35),
                    "пир не передавал данные 35 с, освободили слот для другого пира");
                if last_keepalive.elapsed() >= Duration::from_secs(90) {
                    peer.send(Vec::new()).await?;
                    last_keepalive = Instant::now();
                }
            }
                Some(result) = commits.join_next(), if !commits.is_empty() => { result??; }
            changed = changes.recv() => match changed {
                Ok(index) => peer.send(numbers(4, &[index as u32])).await?,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    for (index, available) in swarm.bitfield().iter().enumerate() {
                        for bit in 0..8 {
                            if available & (0x80 >> bit) != 0 {
                                peer.send(numbers(4, &[(index * 8 + bit) as u32])).await?;
                            }
                        }
                    }
                }
                Err(_) => break,
            },
            frame = peer.receive() => {
                let frame = frame?;
                last_message = Instant::now();
                let Some((&kind, body)) = frame.split_first() else { continue; };
                match kind {
                    0 if body.is_empty() => { choked = true; downloads.clear(); metrics.update(|view| view.choked = true); },
                    1 if body.is_empty() => { choked = false; metrics.update(|view| view.choked = false); },
                    2 if body.is_empty() && !unchoked => { peer.send(vec![1]).await?; unchoked = true; },
                    3 if body.is_empty() && unchoked => { peer.send(vec![0]).await?; unchoked = false; },
                    4 if body.len() == 4 => {
                        if let Some(available) = remote.get_mut(word(body, 0)) && !*available {
                            *available = true;
                            remote_pieces += 1;
                            metrics.update(|view| view.pieces = Some(remote_pieces));
                        }
                    }
                    5 if body.len() == count.div_ceil(8) => {
                        for (index, available) in remote.iter_mut().enumerate() {
                            *available = body[index / 8] & (0x80 >> (index % 8)) != 0;
                        }
                        remote_pieces = remote.iter().filter(|&&available| available).count();
                        metrics.update(|view| view.pieces = Some(remote_pieces));
                    }
                    6 if unchoked && body.len() == 12 => {
                        let (index, begin, len) = (word(body, 0), word(body, 4), word(body, 8));
                        if index < count && (1..=BLOCK).contains(&len)
                            && begin.checked_add(len).is_some_and(|end| end <= swarm.meta.piece_size(index)) && swarm.available(index)
                        {
                            let data = swarm.read(index, begin, len).await?;
                            let mut message = numbers(7, &[index as u32, begin as u32]);
                            message.extend_from_slice(&data);
                            peer.send(message).await?;
                            swarm.uploaded.fetch_add(len as u64, Ordering::Relaxed);
                            metrics.uploaded.fetch_add(len as u64, Ordering::Relaxed);
                            last_payload = Instant::now();
                            *productive = true;
                        }
                    }
                    7 if body.len() > 8 && body.len() <= BLOCK + 8 => {
                        let index = word(body, 0);
                        if let Some(download) = downloads.get_mut(&index)
                            && download.block(word(body, 4), &body[8..])?
                        {
                            swarm.downloaded.fetch_add((body.len() - 8) as u64, Ordering::Relaxed);
                            metrics.downloaded.fetch_add((body.len() - 8) as u64, Ordering::Relaxed);
                            last_payload = Instant::now();
                            *productive = true;
                            if download.done() {
                                let download = downloads.remove(&index).unwrap();
                                    commits.spawn(download.reservation.commit(download.data));
                            }
                        }
                    }
                    20 if peer.extension => {
                        if let Some(data) = body.strip_prefix(&[0]) {
                            let hello = bencode::parse(data)?;
                            if let Some(version) = hello.get(b"v").and_then(|value| value.string().ok()) {
                                let version: String = version.chars().take(128).filter(|ch| !ch.is_control()).collect();
                                if !version.trim().is_empty() {
                                    metrics.update(|view| view.client = Some(version));
                                }
                            }
                            if hello.get(b"m").and_then(|m| m.get(b"ut_metadata")).is_some() {
                                remote_metadata = extension_id(&hello);
                            }
                            if let Some(limit) = hello.get(b"reqq").and_then(|value| value.int().ok()).filter(|&n| n > 0) {
                                request_limit = limit.min(MAX_REQUESTS as i64) as usize;
                            }
                        } else if let Some(data) = body.strip_prefix(&[META_ID])
                            && let Some(id) = remote_metadata
                        {
                            let header = bencode::prefix(data)?;
                            if header.require(b"msg_type")?.int()? == 0 {
                                let piece = usize::try_from(header.require(b"piece")?.int()?)?;
                                let info = &swarm.meta.info;
                                let response = if piece < info.len().div_ceil(BLOCK) {
                                    metadata_message(id, 1, piece, Some(info.len()), &info[piece * BLOCK..((piece + 1) * BLOCK).min(info.len())])
                                } else { metadata_message(id, 2, piece, None, &[]) };
                                peer.send(response).await?;
                            }
                        }
                    }
                    _ => {},
                }
            }
        }
    }
        Ok(())
    }.await;
    downloads.clear();
    while let Some(result) = commits.join_next().await {
        result??;
    }
    transfer
}

fn word(bytes: &[u8], start: usize) -> usize {
    u32::from_be_bytes(bytes[start..start + 4].try_into().unwrap()) as usize
}

fn numbers(kind: u8, values: &[u32]) -> Vec<u8> {
    let mut bytes = vec![kind];
    for value in values {
        bytes.extend_from_slice(&value.to_be_bytes());
    }
    bytes
}

struct Download {
    reservation: Reservation,
    data: Vec<u8>,
    next: usize,
    inflight: BTreeMap<usize, usize>,
    last_block: Instant,
}

impl Download {
    fn new(reservation: Reservation) -> Self {
        Self {
            data: vec![0; reservation.len],
            reservation,
            next: 0,
            inflight: BTreeMap::new(),
            last_block: Instant::now(),
        }
    }

    fn request_blocks(&mut self, requests: &mut Vec<Bytes>, budget: usize) {
        while requests.len() < budget && self.next < self.data.len() {
            let len = BLOCK.min(self.data.len() - self.next);
            requests.push(Bytes::from(numbers(
                6,
                &[self.reservation.index as u32, self.next as u32, len as u32],
            )));
            self.inflight.insert(self.next, len);
            self.next += len;
        }
    }

    fn block(&mut self, begin: usize, data: &[u8]) -> Result<bool> {
        let Some(len) = self.inflight.remove(&begin) else {
            return Ok(false);
        };
        ensure!(len == data.len(), "пир прислал блок неверного размера");
        self.data[begin..begin + len].copy_from_slice(data);
        self.last_block = Instant::now();
        Ok(true)
    }

    fn done(&self) -> bool {
        self.next == self.data.len() && self.inflight.is_empty()
    }
}
