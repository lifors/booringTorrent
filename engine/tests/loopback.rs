use std::{
    collections::HashMap,
    fs,
    net::{Ipv4Addr, SocketAddr},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    sync::{oneshot, watch},
    task::JoinHandle,
    time::timeout,
};
use torrent_engine::{
    CancellationToken, Config, Input, Journal, Magnet, Metainfo, Phase, Progress, hex,
    inspect_files, run, sha1,
};

const PIECE: usize = 8192;
// Tests intentionally run several sessions each; serialize scenarios sharing process quotas.
static TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct Job {
    token: CancellationToken,
    task: JoinHandle<anyhow::Result<()>>,
    progress: watch::Receiver<Progress>,
    journal: Journal,
}

impl Job {
    fn start(input: Input, path: &Path, cache: Option<&Path>) -> Self {
        let mut config = Config::new(path.to_owned());
        config.dht = false;
        config.allow_local_network = true;
        config.public_magnet = true;
        config.allow_existing_files = true;
        config.metadata_cache = cache.map(Path::to_owned);
        Self::configured(input, config)
    }

    fn configured(input: Input, config: Config) -> Self {
        let journal = config.journal.clone();
        let token = CancellationToken::new();
        let (tx, progress) = watch::channel(Progress::new(input.name()));
        let task = tokio::spawn(run(input, config, tx, token.clone()));
        Self {
            token,
            task,
            progress,
            journal,
        }
    }

    async fn until(&mut self, condition: impl FnMut(&Progress) -> bool) -> Progress {
        let diagnostic = self.progress.clone();
        timeout(Duration::from_secs(12), self.progress.wait_for(condition))
            .await
            .unwrap_or_else(|_| panic!("последний статус: {:?}", *diagnostic.borrow()))
            .expect("движок завершился раньше времени")
            .clone()
    }

    async fn stop(self) {
        self.token.cancel();
        timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
}

fn fixture(data: &[u8], name: &str, multi: bool, trackers: &[String]) -> (Vec<u8>, Vec<u8>) {
    let mut info = if multi {
        format!(
            "d5:filesld6:lengthi3000e4:pathl5:a.bineed6:lengthi{}e4:pathl3:sub5:b.bineee",
            data.len() - 3000
        )
        .into_bytes()
    } else {
        format!("d6:lengthi{}e", data.len()).into_bytes()
    };
    info.extend_from_slice(
        format!(
            "4:name{}:{name}12:piece lengthi{PIECE}e6:pieces{}:",
            name.len(),
            data.len().div_ceil(PIECE) * 20
        )
        .as_bytes(),
    );
    for piece in data.chunks(PIECE) {
        info.extend_from_slice(&sha1(piece));
    }
    info.push(b'e');
    let mut torrent = b"d".to_vec();
    if let Some(url) = trackers.first() {
        torrent.extend_from_slice(
            format!("8:announce{}:{url}13:announce-listl", url.len()).as_bytes(),
        );
        for url in trackers {
            torrent.extend_from_slice(format!("l{}:{url}e", url.len()).as_bytes());
        }
        torrent.push(b'e');
    }
    torrent.extend_from_slice(b"4:info");
    torrent.extend_from_slice(&info);
    torrent.push(b'e');
    (torrent, info)
}

async fn http_tracker(expected_hash: [u8; 20], initial: Vec<u16>) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/announce", listener.local_addr().unwrap());
    let expected: String = expected_hash
        .iter()
        .map(|byte| format!("%{byte:02X}"))
        .collect();
    let known = Arc::new(Mutex::new(
        initial
            .into_iter()
            .map(|port| (port, true))
            .collect::<HashMap<_, _>>(),
    ));
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let expected = expected.clone();
            let known = known.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                while request.len() < 16_384 && !request.ends_with(b"\r\n\r\n") {
                    match stream.read_u8().await {
                        Ok(byte) => request.push(byte),
                        Err(_) => return,
                    }
                }
                let text = String::from_utf8(request).unwrap();
                assert!(text.contains(&format!("info_hash={expected}")));
                let query = text
                    .split_ascii_whitespace()
                    .nth(1)
                    .unwrap()
                    .split_once('?')
                    .unwrap()
                    .1;
                let args: HashMap<_, _> = query
                    .split('&')
                    .filter_map(|pair| pair.split_once('='))
                    .collect();
                let port: u16 = args["port"].parse().unwrap();
                let mut peers = Vec::new();
                {
                    let mut known = known.lock().unwrap();
                    match args.get("event").copied() {
                        Some("stopped") => {
                            known.remove(&port);
                        }
                        Some("started") | Some("completed") => {
                            known.insert(port, args["left"] == "0");
                        }
                        _ => {}
                    }
                    for (&other, &seed) in &*known {
                        if other != port && seed {
                            peers.extend_from_slice(&Ipv4Addr::LOCALHOST.octets());
                            peers.extend_from_slice(&other.to_be_bytes());
                        }
                    }
                }
                let mut body = format!(
                    "d8:completei17e10:downloadedi41e10:incompletei23e8:intervali30e5:peers{}:",
                    peers.len()
                )
                .into_bytes();
                body.extend_from_slice(&peers);
                body.push(b'e');
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });
    (url, task)
}

fn data() -> Vec<u8> {
    (0..PIECE * 4 + 701).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn http_download_upload_pause_and_restart() {
    let _serial = TEST_LOCK.lock().await;
    let bytes = data();
    let (_, info) = fixture(&bytes, "sample.bin", false, &[]);
    let (url, tracker) = http_tracker(sha1(&info), vec![]).await;
    let (torrent, _) = fixture(&bytes, "sample.bin", false, &[url]);
    let input = || Input::Torrent(Metainfo::parse(&torrent).unwrap());
    assert_eq!(input().hash(), sha1(&info));
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    fs::write(source.path().join("sample.bin"), &bytes).unwrap();
    let mut partial = bytes[..PIECE * 2].to_vec();
    partial[PIECE] ^= 1;
    fs::write(target.path().join("sample.bin"), partial).unwrap();

    let mut paused = Job::start(input(), target.path(), None);
    let recovered = paused.until(|p| p.phase == Phase::Waiting).await;
    assert_eq!(recovered.verified, PIECE as u64);
    paused.stop().await;

    let mut seed = Job::start(input(), source.path(), None);
    seed.until(|p| p.phase == Phase::Seeding).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut download = Job::start(input(), target.path(), None);
    let completed = download.until(|p| p.phase == Phase::Seeding).await;
    assert!(completed.completed_download);
    seed.until(|p| p.uploaded == (bytes.len() - PIECE) as u64)
        .await;
    download.stop().await;
    seed.stop().await;
    tracker.abort();
    assert_eq!(fs::read(target.path().join("sample.bin")).unwrap(), bytes);

    let mut restarted = Job::start(input(), target.path(), None);
    let recovered = restarted.until(|p| p.phase == Phase::Seeding).await;
    assert!(!recovered.completed_download);
    assert_eq!(recovered.verified, bytes.len() as u64);
    assert_eq!(recovered.down_rate, 0);
    restarted.stop().await;
}

#[tokio::test]
async fn downloads_disjoint_pieces_from_two_peers() {
    let _serial = TEST_LOCK.lock().await;
    let bytes = data();
    let (torrent, info) = fixture(&bytes, "pair.bin", false, &[]);
    let seed_one = tempfile::tempdir().unwrap();
    let seed_two = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    fs::write(seed_one.path().join("pair.bin"), &bytes[..2 * PIECE]).unwrap();
    let mut second = vec![0; 2 * PIECE];
    second.extend_from_slice(&bytes[2 * PIECE..]);
    fs::write(seed_two.path().join("pair.bin"), second).unwrap();
    let input = || Input::Torrent(Metainfo::parse(&torrent).unwrap());
    let mut one = Job::start(input(), seed_one.path(), None);
    let mut two = Job::start(input(), seed_two.path(), None);
    let ports = vec![
        one.until(|p| p.phase == Phase::Waiting).await.port,
        two.until(|p| p.phase == Phase::Waiting).await.port,
    ];
    let (url, tracker) = http_tracker(sha1(&info), ports).await;
    let (torrent, _) = fixture(&bytes, "pair.bin", false, &[url]);
    let mut job = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        target.path(),
        None,
    );
    job.until(|p| p.phase == Phase::Seeding).await;
    one.until(|p| p.uploaded > 0).await;
    two.until(|p| p.uploaded > 0).await;
    job.stop().await;
    one.stop().await;
    two.stop().await;
    tracker.abort();
    assert_eq!(fs::read(target.path().join("pair.bin")).unwrap(), bytes);
}

#[tokio::test]
async fn magnet_metadata_and_files_across_piece_boundary() {
    let _serial = TEST_LOCK.lock().await;
    let bytes = data();
    let (torrent, info) = fixture(&bytes, "bundle", true, &[]);
    let seed_folder = tempfile::tempdir().unwrap();
    fs::create_dir_all(seed_folder.path().join("bundle/sub")).unwrap();
    fs::write(seed_folder.path().join("bundle/a.bin"), &bytes[..3000]).unwrap();
    fs::write(seed_folder.path().join("bundle/sub/b.bin"), &bytes[3000..]).unwrap();
    let target = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let cache = state.path().join("test.info");
    let mut seed = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        seed_folder.path(),
        None,
    );
    let port = seed.until(|p| p.phase == Phase::Seeding).await.port;
    let uri = format!(
        "magnet:?xt=urn:btih:{}&x.pe=127.0.0.1:{port}",
        hex(&sha1(&info))
    );
    let input = || Input::Magnet(Magnet::parse(&uri).unwrap());
    let mut download = Job::start(input(), target.path(), Some(&cache));
    let complete = download.until(|p| p.phase == Phase::Seeding).await;
    assert_eq!(
        complete
            .files
            .iter()
            .map(|file| file.verified)
            .collect::<Vec<_>>(),
        [3000, (bytes.len() - 3000) as u64]
    );
    download.stop().await;
    seed.stop().await;
    assert_eq!(fs::read(&cache).unwrap(), info);
    assert_eq!(
        fs::read(target.path().join("bundle/a.bin")).unwrap(),
        bytes[..3000]
    );
    assert_eq!(
        fs::read(target.path().join("bundle/sub/b.bin")).unwrap(),
        bytes[3000..]
    );
    let mut restarted = Job::start(input(), target.path(), Some(&cache));
    restarted.until(|p| p.phase == Phase::Seeding).await;
    restarted.stop().await;
}

#[tokio::test]
async fn inspects_partial_files_read_only_and_counts_shared_pieces() {
    let _serial = TEST_LOCK.lock().await;
    let bytes = data();
    let (torrent, _) = fixture(&bytes, "bundle", true, &[]);
    let input = || Input::Torrent(Metainfo::parse(&torrent).unwrap());
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("bundle");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("a.bin"), &bytes[..3000]).unwrap();
    let inspect = || {
        inspect_files(
            input(),
            root.path().to_owned(),
            root.path().join("cache"),
            CancellationToken::new(),
        )
    };
    let missing = inspect().await.unwrap().unwrap();
    assert_eq!(missing.verified, 0);
    assert_eq!(missing.files.len(), 2);
    assert!(!folder.join("sub").exists());
    fs::create_dir(folder.join("sub")).unwrap();
    fs::write(folder.join("sub/b.bin"), &bytes[3000..PIECE]).unwrap();
    let partial = inspect().await.unwrap().unwrap();
    assert_eq!(partial.verified, PIECE as u64);
    assert_eq!(partial.files[0].verified, 3000);
    assert_eq!(partial.files[1].verified, (PIECE - 3000) as u64);
    assert_eq!(partial.verified_pieces, 1);
    assert_eq!(partial.files[0].pieces, 1);
    assert_eq!(partial.files[0].verified_pieces, 1);
    assert_eq!(partial.files[1].verified_pieces, 1);
    assert_eq!(
        fs::read(folder.join("sub/b.bin")).unwrap(),
        bytes[3000..PIECE]
    );
}

#[tokio::test]
async fn rejects_corrupt_blocks_from_tcp_peer() {
    let _serial = TEST_LOCK.lock().await;
    let data = vec![9; PIECE];
    let (_, info) = fixture(&data, "bad.bin", false, &[]);
    let hash = sha1(&info);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, tracker) = http_tracker(hash, vec![listener.local_addr().unwrap().port()]).await;
    let (torrent, _) = fixture(&data, "bad.bin", false, &[url]);
    let seed = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut handshake = [0; 68];
        stream.read_exact(&mut handshake).await.unwrap();
        assert_eq!(&handshake[28..48], &hash);
        handshake[25] = 0;
        handshake[48..].fill(42);
        stream.write_all(&handshake).await.unwrap();
        stream
            .write_all(b"\0\0\0\x02\x05\x80\0\0\0\x01\x01")
            .await
            .unwrap();
        let mut message = [0; 13];
        loop {
            let len = stream.read_u32().await.unwrap() as usize;
            stream.read_exact(&mut message[..len]).await.unwrap();
            if message[0] == 6 {
                break;
            }
        }
        assert_eq!(
            u32::from_be_bytes(message[9..13].try_into().unwrap()),
            PIECE as u32
        );
        stream.write_u32((PIECE + 9) as u32).await.unwrap();
        stream.write_all(b"\x07\0\0\0\0\0\0\0\0").await.unwrap();
        stream.write_all(&vec![0; PIECE]).await.unwrap();
    });
    let target = tempfile::tempdir().unwrap();
    let mut job = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        target.path(),
        None,
    );
    let journal = job.journal.clone();
    let rejected = job
        .until(|_| {
            journal
                .snapshot()
                .iter()
                .any(|entry| entry.message.contains("SHA-1"))
        })
        .await;
    assert_eq!(rejected.verified, 0);
    job.stop().await;
    seed.await.unwrap();
    tracker.abort();
    assert!(fs::read(target.path().join("bad.bin")).unwrap().is_empty());
}

#[tokio::test]
async fn isolates_peer_failures_and_keeps_a_working_connection() {
    let _serial = TEST_LOCK.lock().await;
    let bytes = b"controlled peer payload";
    let (_, info) = fixture(bytes, "recovery.bin", false, &[]);
    let refused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let early = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let working = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let refused_addr = refused.local_addr().unwrap();
    let early_addr = early.local_addr().unwrap();
    let silent_addr = silent.local_addr().unwrap();
    let (url, tracker) = http_tracker(
        sha1(&info),
        vec![
            refused_addr.port(),
            early_addr.port(),
            silent_addr.port(),
            working.local_addr().unwrap().port(),
        ],
    )
    .await;
    drop(refused);
    let early = tokio::spawn(async move {
        let (mut stream, _) = early.accept().await.unwrap();
        let mut hello = [0; 68];
        stream.read_exact(&mut hello).await.unwrap();
        stream.shutdown().await.unwrap();
    });
    let silent = tokio::spawn(async move {
        let (_stream, _) = silent.accept().await.unwrap();
        std::future::pending::<()>().await;
    });
    let (send_block, unchoke) = oneshot::channel();
    let working = tokio::spawn(async move {
        let (mut stream, _) = working.accept().await.unwrap();
        let mut hello = [0; 68];
        stream.read_exact(&mut hello).await.unwrap();
        hello[25] = 0x10;
        hello[48..].fill(42);
        stream.write_all(&hello).await.unwrap();
        stream.write_all(b"\0\0\0\x02\x05\x80").await.unwrap();
        let extension = b"\x14\0d1:v10:TestPeer/1e";
        stream.write_u32(extension.len() as u32).await.unwrap();
        stream.write_all(extension).await.unwrap();
        unchoke.await.unwrap();
        stream.write_all(b"\0\0\0\x01\x01").await.unwrap();
        loop {
            let len = stream.read_u32().await.unwrap() as usize;
            let mut frame = vec![0; len];
            stream.read_exact(&mut frame).await.unwrap();
            if frame.first() == Some(&6) {
                break;
            }
        }
        stream.write_u32((bytes.len() + 9) as u32).await.unwrap();
        stream.write_all(b"\x07\0\0\0\0\0\0\0\0").await.unwrap();
        stream.write_all(bytes).await.unwrap();
        stream.shutdown().await.unwrap();
        let _ = stream.read_to_end(&mut Vec::new()).await;
    });
    let (torrent, _) = fixture(bytes, "recovery.bin", false, &[url]);
    let target = tempfile::tempdir().unwrap();
    let mut job = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        target.path(),
        None,
    );
    let waiting = job
        .until(|p| {
            p.phase == Phase::WaitingData
                && p.peer_details
                    .iter()
                    .any(|peer| peer.client.as_deref() == Some("TestPeer/1"))
        })
        .await;
    assert_eq!(waiting.peers, 1);
    assert_eq!(waiting.down_rate, 0);
    assert_eq!(waiting.peer_details[0].pieces, Some(1));
    assert!(waiting.peer_details[0].choked);
    let http = waiting
        .trackers
        .iter()
        .find(|tracker| tracker.endpoint.starts_with("http://"))
        .unwrap();
    assert_eq!(
        (http.seeders, http.leechers, http.completed),
        (Some(17), Some(23), Some(41))
    );
    assert!(http.next_update.is_some());
    assert!(http.last_update.is_some());
    let journal = job.journal.clone();
    job.until(|_| {
        let entries = journal.snapshot();
        [
            (refused_addr, "отклонил"),
            (early_addr, "оборвал"),
            (silent_addr, "истекло"),
        ]
        .into_iter()
        .all(|(address, reason)| {
            entries.iter().any(|entry| {
                entry.message.contains(&address.to_string()) && entry.message.contains(reason)
            })
        })
    })
    .await;
    send_block.send(()).unwrap();
    job.until(|p| p.phase == Phase::Seeding).await;
    job.stop().await;
    working.await.unwrap();
    early.await.unwrap();
    silent.abort();
    tracker.abort();
    assert_eq!(fs::read(target.path().join("recovery.bin")).unwrap(), bytes);
}

#[tokio::test]
async fn pipelines_across_pieces_within_the_peers_request_limit() {
    let _serial = TEST_LOCK.lock().await;
    async fn request(stream: &mut TcpStream) -> [u8; 12] {
        loop {
            let len = stream.read_u32().await.unwrap() as usize;
            let mut frame = vec![0; len];
            stream.read_exact(&mut frame).await.unwrap();
            if frame.first() == Some(&6) {
                return frame[1..].try_into().unwrap();
            }
        }
    }

    async fn respond(stream: &mut TcpStream, request: &[u8; 12], bytes: &[u8]) {
        let index = u32::from_be_bytes(request[..4].try_into().unwrap()) as usize;
        let begin = u32::from_be_bytes(request[4..8].try_into().unwrap()) as usize;
        let len = u32::from_be_bytes(request[8..].try_into().unwrap()) as usize;
        let offset = index * PIECE + begin;
        stream.write_u32((len + 9) as u32).await.unwrap();
        stream.write_u8(7).await.unwrap();
        stream.write_all(&request[..8]).await.unwrap();
        stream
            .write_all(&bytes[offset..offset + len])
            .await
            .unwrap();
    }

    let bytes = data();
    let (_, info) = fixture(&bytes, "pipeline.bin", false, &[]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, tracker) =
        http_tracker(sha1(&info), vec![listener.local_addr().unwrap().port()]).await;
    let (torrent, _) = fixture(&bytes, "pipeline.bin", false, &[url]);
    let source = bytes.clone();
    let seed = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.set_nodelay(true).unwrap();
        let mut handshake = [0; 68];
        stream.read_exact(&mut handshake).await.unwrap();
        handshake[48..].fill(42);
        stream.write_all(&handshake).await.unwrap();
        stream.write_all(b"\0\0\0\x02\x05\xf8").await.unwrap();
        let hello = b"\x14\0d1:mde4:reqqi3ee";
        stream.write_u32(hello.len() as u32).await.unwrap();
        stream.write_all(hello).await.unwrap();
        stream.write_all(b"\0\0\0\x01\x01").await.unwrap();
        let first = timeout(Duration::from_secs(2), async {
            [
                request(&mut stream).await,
                request(&mut stream).await,
                request(&mut stream).await,
            ]
        })
        .await
        .expect("requests must span three pieces before any response");
        assert_eq!(
            first
                .iter()
                .map(|r| r[..4].to_vec())
                .collect::<std::collections::HashSet<_>>()
                .len(),
            3
        );
        assert!(
            timeout(Duration::from_millis(100), request(&mut stream))
                .await
                .is_err()
        );
        for block in first.iter().rev() {
            respond(&mut stream, block, &source).await;
        }
        for _ in 0..2 {
            let block = request(&mut stream).await;
            respond(&mut stream, &block, &source).await;
        }
        stream.shutdown().await.unwrap();
        let mut replies = Vec::new();
        let _ = timeout(Duration::from_secs(5), stream.read_to_end(&mut replies)).await;
    });
    let target = tempfile::tempdir().unwrap();
    let mut job = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        target.path(),
        None,
    );
    job.until(|p| p.phase == Phase::Seeding).await;
    job.stop().await;
    seed.await.unwrap();
    tracker.abort();
    assert_eq!(fs::read(target.path().join("pipeline.bin")).unwrap(), bytes);
}

#[tokio::test]
async fn udp_tracker_finds_a_tcp_seed() {
    let _serial = TEST_LOCK.lock().await;
    let bytes = data();
    let (torrent, info) = fixture(&bytes, "udp.bin", false, &[]);
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    fs::write(source.path().join("udp.bin"), &bytes).unwrap();
    let mut seed = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        source.path(),
        None,
    );
    let peer = SocketAddr::from((
        [127, 0, 0, 1],
        seed.until(|p| p.phase == Phase::Seeding).await.port,
    ));
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let url = format!("udp://{}/announce", socket.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let mut request = [0; 256];
        let (len, address) = socket.recv_from(&mut request).await.unwrap();
        assert_eq!(len, 16);
        assert_eq!(&request[..8], &0x0417_2710_1980u64.to_be_bytes());
        let mut reply = vec![0; 4];
        reply.extend_from_slice(&request[12..16]);
        reply.extend_from_slice(&123u64.to_be_bytes());
        socket.send_to(&reply, address).await.unwrap();
        let (len, address) = socket.recv_from(&mut request).await.unwrap();
        assert_eq!(len, 98);
        assert_eq!(&request[16..36], &sha1(&info));
        let mut reply = 1u32.to_be_bytes().to_vec();
        reply.extend_from_slice(&request[12..16]);
        reply.extend_from_slice(&30u32.to_be_bytes());
        reply.extend_from_slice(&7u32.to_be_bytes());
        reply.extend_from_slice(&12u32.to_be_bytes());
        reply.extend_from_slice(&[127, 0, 0, 1]);
        reply.extend_from_slice(&peer.port().to_be_bytes());
        socket.send_to(&reply, address).await.unwrap();
    });
    let (torrent, _) = fixture(&bytes, "udp.bin", false, &[url]);
    let mut job = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        target.path(),
        None,
    );
    let complete = job.until(|p| p.phase == Phase::Seeding).await;
    let udp = complete
        .trackers
        .iter()
        .find(|tracker| tracker.endpoint.starts_with("udp://"))
        .unwrap();
    assert_eq!(
        (udp.seeders, udp.leechers, udp.completed),
        (Some(12), Some(7), None)
    );
    assert!(udp.last_update.is_some());
    job.stop().await;
    seed.stop().await;
    server.await.unwrap();
    assert_eq!(fs::read(target.path().join("udp.bin")).unwrap(), bytes);
}

#[test]
fn eta_uses_remaining_verified_bytes_and_requires_an_active_rate() {
    let mut progress = Progress::new("eta");
    progress.total = 100;
    progress.verified = 20;
    progress.down_rate = 30;
    assert_eq!(progress.eta(), None);
    progress.phase = Phase::Downloading;
    assert_eq!(progress.eta(), Some(Duration::from_secs(3)));
    progress.down_rate = 0;
    assert_eq!(progress.eta(), None);
    progress.down_rate = 30;
    progress.verified = 100;
    assert_eq!(progress.eta(), None);
}

#[tokio::test]
async fn rejects_unsafe_paths_and_hard_links() {
    let _serial = TEST_LOCK.lock().await;
    for name in [
        "../escape",
        "C:\\escape",
        "file:stream",
        "NUL.txt",
        "trailing. ",
        "..",
    ] {
        let (torrent, _) = fixture(b"hello", name, false, &[]);
        assert!(Metainfo::parse(&torrent).is_err(), "accepted {name}");
    }
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let victim = outside.path().join("original.bin");
    fs::write(&victim, b"hello").unwrap();
    fs::hard_link(&victim, root.path().join("inside.bin")).unwrap();
    let (torrent, _) = fixture(b"world", "inside.bin", false, &[]);
    let job = Job::start(
        Input::Torrent(Metainfo::parse(&torrent).unwrap()),
        root.path(),
        None,
    );
    assert!(
        timeout(Duration::from_secs(3), job.task)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    assert_eq!(fs::read(victim).unwrap(), b"hello");
}

#[tokio::test]
async fn unknown_magnet_requires_public_opt_in_before_discovery() {
    let _serial = TEST_LOCK.lock().await;
    let root = tempfile::tempdir().unwrap();
    let peer = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let uri = format!(
        "magnet:?xt=urn:btih:{}&x.pe={}",
        "01".repeat(20),
        peer.local_addr().unwrap()
    );
    let mut config = Config::new(root.path().to_owned());
    config.allow_local_network = true;
    // DHT is enabled, but neither x.pe nor DHT may be used without public_magnet.
    let job = Job::configured(Input::Magnet(Magnet::parse(&uri).unwrap()), config);
    let error = timeout(Duration::from_secs(3), job.task)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Для безопасного поиска magnet нужен трекер")
    );
    assert!(
        timeout(Duration::from_millis(100), peer.accept())
            .await
            .is_err()
    );
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn fifth_session_queues_and_cancellation_releases_capacity() {
    let _serial = TEST_LOCK.lock().await;
    let roots: Vec<_> = (0..5).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut jobs = Vec::new();
    for root in &roots[..4] {
        let (torrent, _) = fixture(b"", "empty.bin", false, &[]);
        let mut config = Config::new(root.path().to_owned());
        config.dht = false;
        let mut job = Job::configured(Input::Torrent(Metainfo::parse(&torrent).unwrap()), config);
        job.until(|p| p.phase == Phase::Seeding).await;
        jobs.push(job);
    }
    let (torrent, _) = fixture(b"", "empty.bin", false, &[]);
    let mut config = Config::new(roots[4].path().to_owned());
    config.dht = false;
    let mut fifth = Job::configured(Input::Torrent(Metainfo::parse(&torrent).unwrap()), config);
    fifth.until(|p| p.phase == Phase::Queued).await;
    assert!(!roots[4].path().join("empty.bin").exists());
    jobs.pop().unwrap().stop().await;
    fifth.until(|p| p.phase == Phase::Seeding).await;
    fifth.stop().await;
    for job in jobs {
        job.stop().await;
    }
}
