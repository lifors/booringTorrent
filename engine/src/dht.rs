use crate::{bencode, limits, metainfo::Hash, network::NetworkPolicy, tracker::compact};
use anyhow::{Result, ensure};
use futures_util::{StreamExt, stream};
use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    time::Duration,
};
use tokio::{
    net::{UdpSocket, lookup_host},
    time::timeout,
};

const BOOTSTRAP: [(&str, u16); 3] = [
    ("router.bittorrent.com", 6881),
    ("router.utorrent.com", 6881),
    ("dht.transmissionbt.com", 6881),
];

pub(crate) async fn discover(
    hash: Hash,
    id: Hash,
    port: Option<u16>,
    network: NetworkPolicy,
) -> Vec<SocketAddr> {
    let mut pending = HashMap::new();
    let addresses = BOOTSTRAP.map(|(host, port)| format!("{host}:{port}"));
    let mut bootstrap = stream::iter(addresses)
        .map(|address| async move { timeout(Duration::from_secs(4), lookup_host(address)).await })
        .buffer_unordered(3);
    while let Some(result) = bootstrap.next().await {
        if let Ok(Ok(addresses)) = result {
            pending.extend(
                addresses
                    .filter(SocketAddr::is_ipv4)
                    .take(4)
                    .map(|address| (address, [0; 20])),
            );
        }
    }
    lookup(hash, id, port, pending, network).await
}

async fn lookup(
    hash: Hash,
    id: Hash,
    port: Option<u16>,
    mut pending: HashMap<SocketAddr, Hash>,
    network: NetworkPolicy,
) -> Vec<SocketAddr> {
    let mut seen = HashSet::new();
    let mut peers = HashSet::new();
    let mut tokens = Vec::new();
    for _ in 0..10 {
        let mut nearest: Vec<_> = pending
            .iter()
            .map(|(&address, &node)| (address, distance(node, hash)))
            .collect();
        nearest.sort_unstable_by_key(|(_, distance)| *distance);
        nearest.truncate(8);
        if nearest.is_empty() {
            break;
        }
        for (address, _) in &nearest {
            pending.remove(address);
            seen.insert(*address);
        }
        let mut replies =
            stream::iter(nearest)
                .map(|(address, _)| async move {
                    (address, get_peers(address, id, hash, network).await)
                })
                .buffer_unordered(8);
        while let Some((address, result)) = replies.next().await {
            if let Ok(reply) = result {
                peers.extend(reply.peers);
                if let Some(token) = reply.token {
                    tokens.push((distance(reply.id, hash), address, token));
                }
                for (node, address) in reply.nodes {
                    if !seen.contains(&address) {
                        pending.insert(address, node);
                    }
                }
            }
        }
        if peers.len() >= 80 {
            break;
        }
    }
    if let Some(port) = port {
        tokens.sort_unstable_by_key(|(distance, _, _)| *distance);
        stream::iter(tokens.into_iter().take(8))
            .for_each_concurrent(8, |(_, address, token)| async move {
                let mut args = b"d2:id20:".to_vec();
                args.extend_from_slice(&id);
                args.extend_from_slice(b"9:info_hash20:");
                args.extend_from_slice(&hash);
                args.extend_from_slice(format!("4:porti{port}e5:token").as_bytes());
                bencode::bytes(&mut args, &token);
                args.push(b'e');
                let _ = query(address, b"announce_peer", &args, network).await;
            })
            .await;
    }
    peers.into_iter().take(256).collect()
}

fn distance(node: Hash, hash: Hash) -> Hash {
    std::array::from_fn(|i| node[i] ^ hash[i])
}

struct Reply {
    id: Hash,
    nodes: Vec<(Hash, SocketAddr)>,
    peers: Vec<SocketAddr>,
    token: Option<Vec<u8>>,
}

async fn get_peers(
    address: SocketAddr,
    id: Hash,
    hash: Hash,
    network: NetworkPolicy,
) -> Result<Reply> {
    let mut args = b"d2:id20:".to_vec();
    args.extend_from_slice(&id);
    args.extend_from_slice(b"9:info_hash20:");
    args.extend_from_slice(&hash);
    args.push(b'e');
    let data = query(address, b"get_peers", &args, network).await?;
    let response = bencode::parse(&data)?;
    let reply = response.require(b"r")?;
    let id = reply.require(b"id")?.bytes()?.try_into()?;
    let token = reply
        .get(b"token")
        .and_then(|node| node.bytes().ok())
        .filter(|bytes| bytes.len() <= 128)
        .map(<[u8]>::to_vec);
    let mut nodes = Vec::new();
    if let Some(bytes) = reply.get(b"nodes").and_then(|node| node.bytes().ok()) {
        for entry in bytes.chunks_exact(26).take(32) {
            let ip = Ipv4Addr::new(entry[20], entry[21], entry[22], entry[23]);
            let port = u16::from_be_bytes([entry[24], entry[25]]);
            if port != 0 && !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast() {
                nodes.push((
                    entry[..20].try_into().unwrap(),
                    SocketAddrV4::new(ip, port).into(),
                ));
            }
        }
    }
    let mut peers = Vec::new();
    if let Some(values) = reply.get(b"values").and_then(|node| node.list().ok()) {
        for entry in values.iter().take(128) {
            if let Ok(bytes) = entry.bytes()
                && matches!(bytes.len(), 6 | 18)
            {
                peers.extend(compact(bytes, bytes.len() == 18));
            }
        }
    }
    Ok(Reply {
        id,
        nodes,
        peers,
        token,
    })
}

async fn query(
    address: SocketAddr,
    method: &[u8],
    args: &[u8],
    network: NetworkPolicy,
) -> Result<Vec<u8>> {
    network.check(address)?;
    let _connection = limits::CONNECTIONS.acquire().await?;
    let tx = rand::random::<[u8; 4]>();
    let mut data = b"d1:a".to_vec();
    data.extend_from_slice(args);
    data.extend_from_slice(b"1:q");
    bencode::bytes(&mut data, method);
    data.extend_from_slice(b"2:roi1e1:t4:");
    data.extend_from_slice(&tx);
    data.extend_from_slice(b"1:y1:qe");
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    socket.connect(address).await?;
    socket.send(&data).await?;
    let mut buffer = vec![0; 4096];
    let len = timeout(Duration::from_secs(2), socket.recv(&mut buffer)).await??;
    buffer.truncate(len);
    let response = bencode::parse(&buffer)?;
    ensure!(
        response.require(b"t")?.bytes()? == tx && response.require(b"y")?.bytes()? == b"r",
        "некорректный ответ DHT"
    );
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_local_routing_nodes_before_sending() {
        let target = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        assert!(
            query(
                target.local_addr().unwrap(),
                b"get_peers",
                b"de",
                NetworkPolicy::default()
            )
            .await
            .is_err()
        );
        let mut buffer = [0; 100];
        assert!(
            timeout(Duration::from_millis(100), target.recv(&mut buffer))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn follows_closer_nodes_and_announces_to_token_issuers() {
        let hash = [3; 20];
        let bootstrap = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = bootstrap.local_addr().unwrap();
        let closer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let closer_port = closer.local_addr().unwrap().port();
        let bootstrap = tokio::spawn(async move {
            let mut buffer = [0; 512];
            let (size, from) = bootstrap.recv_from(&mut buffer).await.unwrap();
            let request = bencode::parse(&buffer[..size]).unwrap();
            assert_eq!(
                request.require(b"q").unwrap().bytes().unwrap(),
                b"get_peers"
            );
            let mut reply = b"d1:rd2:id20:".to_vec();
            reply.extend_from_slice(&[0; 20]);
            reply.extend_from_slice(b"5:nodes26:");
            reply.extend_from_slice(&[3; 20]);
            reply.extend_from_slice(&[127, 0, 0, 1]);
            reply.extend_from_slice(&closer_port.to_be_bytes());
            response(
                &bootstrap,
                from,
                request.require(b"t").unwrap().bytes().unwrap(),
                reply,
            )
            .await;
        });
        let closer = tokio::spawn(async move {
            let mut buffer = [0; 512];
            let (size, from) = closer.recv_from(&mut buffer).await.unwrap();
            let request = bencode::parse(&buffer[..size]).unwrap();
            assert_eq!(
                request
                    .require(b"a")
                    .unwrap()
                    .require(b"info_hash")
                    .unwrap()
                    .bytes()
                    .unwrap(),
                &hash
            );
            let mut reply = b"d1:rd2:id20:".to_vec();
            reply.extend_from_slice(&hash);
            reply.extend_from_slice(b"5:token3:abc6:valuesl6:\x7f\0\0\x01\x1a\xe1e");
            response(
                &closer,
                from,
                request.require(b"t").unwrap().bytes().unwrap(),
                reply,
            )
            .await;
            let (size, from) = closer.recv_from(&mut buffer).await.unwrap();
            let request = bencode::parse(&buffer[..size]).unwrap();
            assert_eq!(
                request.require(b"q").unwrap().bytes().unwrap(),
                b"announce_peer"
            );
            let args = request.require(b"a").unwrap();
            assert_eq!(args.require(b"token").unwrap().bytes().unwrap(), b"abc");
            assert_eq!(args.require(b"port").unwrap().int().unwrap(), 4321);
            let mut reply = b"d1:rd2:id20:".to_vec();
            reply.extend_from_slice(&hash);
            response(
                &closer,
                from,
                request.require(b"t").unwrap().bytes().unwrap(),
                reply,
            )
            .await;
        });
        let pending = HashMap::from([(address, [0; 20])]);
        let peers = lookup(
            hash,
            [8; 20],
            Some(4321),
            pending,
            NetworkPolicy { allow_local: true },
        )
        .await;
        assert_eq!(peers, ["127.0.0.1:6881".parse::<SocketAddr>().unwrap()]);
        bootstrap.await.unwrap();
        timeout(Duration::from_secs(3), closer)
            .await
            .unwrap()
            .unwrap();
    }

    async fn response(socket: &UdpSocket, from: SocketAddr, transaction: &[u8], mut data: Vec<u8>) {
        data.extend_from_slice(b"e1:t");
        bencode::bytes(&mut data, transaction);
        data.extend_from_slice(b"1:y1:re");
        socket.send_to(&data, from).await.unwrap();
    }
}
