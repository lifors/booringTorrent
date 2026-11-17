use anyhow::{Context, Result, ensure};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{net::lookup_host, time::timeout};
use url::{Host, Url};

#[derive(Clone, Copy, Default)]
pub(crate) struct NetworkPolicy {
    pub allow_local: bool,
}

impl NetworkPolicy {
    pub fn check(self, address: SocketAddr) -> Result<()> {
        let ip = address.ip();
        ensure!(
            address.port() != 0 && !ip.is_unspecified() && !ip.is_multicast(),
            "недопустимый сетевой адрес"
        );
        ensure!(
            !matches!(ip, IpAddr::V4(ip) if ip.is_broadcast()),
            "широковещательный адрес запрещён"
        );
        ensure!(
            self.allow_local || public_ip(ip),
            "доступ к локальной или служебной сети запрещён"
        );
        Ok(())
    }

    pub fn check_url(self, url: &Url) -> Result<()> {
        ensure!(
            matches!(url.scheme(), "http" | "https" | "udp"),
            "недопустимый протокол трекера"
        );
        let port = url.port_or_known_default().context("трекер без порта")?;
        match url.host().context("трекер без адреса")? {
            Host::Ipv4(ip) => self.check(SocketAddr::new(ip.into(), port))?,
            Host::Ipv6(ip) => self.check(SocketAddr::new(ip.into(), port))?,
            Host::Domain(_) => {} // The resolver validates the actual connection addresses.
        }
        Ok(())
    }

    pub async fn resolve(self, host: &str, port: u16) -> Result<Vec<SocketAddr>> {
        let addresses: Vec<_> = timeout(Duration::from_secs(5), lookup_host((host, port)))
            .await??
            .take(32)
            .collect();
        ensure!(!addresses.is_empty(), "сетевой адрес не найден");
        for &address in &addresses {
            self.check(address)?;
        }
        Ok(addresses)
    }

    pub fn client(self) -> Result<reqwest::Client> {
        Ok(self.client_builder().build()?)
    }

    fn client_builder(self) -> reqwest::ClientBuilder {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(12))
            .connect_timeout(Duration::from_secs(5))
            .pool_max_idle_per_host(0)
            .no_proxy()
            .referer(false)
            .dns_resolver(Arc::new(self))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 3 {
                    return attempt.error("слишком много перенаправлений трекера");
                }
                if attempt.previous().last().is_some_and(|previous| {
                    previous.scheme() == "https" && attempt.url().scheme() != "https"
                }) {
                    return attempt.error("понижение HTTPS запрещено");
                }
                if let Err(error) = self.check_url(attempt.url()) {
                    return attempt.error(error.to_string());
                }
                attempt.follow()
            }))
            .user_agent("BoringTorrent/0.1")
    }
}

impl Resolve for NetworkPolicy {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = *self;
        Box::pin(async move {
            // Resolve once and pass these checked addresses directly to the connector.
            let addresses = policy.resolve(name.as_str(), 80).await?;
            let addresses: Addrs = Box::new(addresses.into_iter().map(|mut address| {
                address.set_port(0);
                address
            }));
            Ok(addresses)
        })
    }
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a == 10
                || a == 127
                || a >= 224
                || (a == 100 && (64..=127).contains(&b))
                || (a == 169 && b == 254)
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && ((b == 0 && (c == 0 || c == 2)) || b == 168))
                || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
                || (a == 203 && b == 0 && c == 113))
        }
        IpAddr::V6(ip) => {
            if let Some(ip) = ip.to_ipv4_mapped() {
                return public_ip(ip.into());
            }
            let s = ip.segments();
            // Only ordinary global unicast; reject transition and special-purpose ranges.
            (s[0] & 0xe000) == 0x2000
                && !(s[0] == 0x2001 && (s[1] < 0x0200 || s[1] == 0x0db8))
                && s[0] != 0x2002
                && !(s[0] == 0x3fff && s[1] < 0x1000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_special_addresses_including_mapped_ipv6() {
        let policy = NetworkPolicy::default();
        for ip in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::",
        ] {
            assert!(
                policy
                    .check(SocketAddr::new(ip.parse().unwrap(), 80))
                    .is_err(),
                "{ip}"
            );
        }
        for ip in [
            "8.8.8.8",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            policy
                .check(SocketAddr::new(ip.parse().unwrap(), 80))
                .unwrap();
        }
        assert!(
            policy
                .check_url(&Url::parse("http://2130706433/announce").unwrap())
                .is_err()
        );
        NetworkPolicy { allow_local: true }
            .check("127.0.0.1:80".parse().unwrap())
            .unwrap();
    }

    #[tokio::test]
    async fn dns_cannot_bypass_address_policy() {
        assert!(
            NetworkPolicy::default()
                .resolve("localhost", 80)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn untrusted_peer_and_tracker_cannot_contact_loopback() {
        use crate::{peer, tracker};
        use tokio::net::{TcpListener, UdpSocket};
        let policy = NetworkPolicy::default();
        let tcp = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = tcp.local_addr().unwrap();
        assert!(
            peer::fetch_metadata(address, [1; 20], [2; 20], policy)
                .await
                .is_err()
        );
        let announce = tracker::Announce {
            hash: [1; 20],
            peer_id: [2; 20],
            port: 1234,
            downloaded: 0,
            uploaded: 0,
            left: 1,
            event: tracker::Event::Started,
        };
        for url in [
            format!("http://{address}/announce"),
            format!("udp://{}/announce", udp.local_addr().unwrap()),
        ] {
            assert!(
                tracker::announce(
                    &policy.client().unwrap(),
                    &Url::parse(&url).unwrap(),
                    announce,
                    policy
                )
                .await
                .is_err()
            );
        }
        assert!(
            timeout(Duration::from_millis(100), tcp.accept())
                .await
                .is_err()
        );
        let mut buffer = [0; 100];
        assert!(
            timeout(Duration::from_millis(100), udp.recv(&mut buffer))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn redirects_cannot_reach_local_services() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        for host in ["127.0.0.1", "localhost"] {
            let first = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let first_address = first.local_addr().unwrap();
            let target_port = target.local_addr().unwrap().port();
            let server = tokio::spawn(async move {
                let (mut socket, _) = first.accept().await.unwrap();
                let mut buffer = [0; 4096];
                socket.read(&mut buffer).await.unwrap();
                socket.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{host}:{target_port}/private\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
            });
            // Route only the simulated public first hop to our local test server.
            let client = NetworkPolicy::default()
                .client_builder()
                .resolve("public.test", first_address)
                .build()
                .unwrap();
            assert!(
                client
                    .get(format!(
                        "http://public.test:{}/announce",
                        first_address.port()
                    ))
                    .send()
                    .await
                    .is_err()
            );
            server.await.unwrap();
            assert!(
                timeout(Duration::from_millis(100), target.accept())
                    .await
                    .is_err()
            );
        }
    }
}
