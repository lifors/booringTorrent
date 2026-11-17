use crate::bencode::{self, Node};
use anyhow::{Context, Result, ensure};
use sha1::{Digest, Sha1};
use std::{collections::HashMap, path::PathBuf};
use url::Url;

pub const MAX_META: usize = 8 * 1024 * 1024;
pub type Hash = [u8; 20];

pub fn sha1(data: &[u8]) -> Hash {
    Sha1::digest(data).into()
}

#[derive(Debug)]
pub(crate) struct FileSpec {
    pub path: PathBuf,
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug)]
pub struct Metainfo {
    pub hash: Hash,
    pub name: String,
    pub length: u64,
    pub trackers: Vec<Url>,
    pub private: bool,
    pub(crate) info: Vec<u8>,
    pub(crate) files: Vec<FileSpec>,
    pub(crate) piece_length: usize,
    pub(crate) pieces: Vec<Hash>,
}

impl Metainfo {
    pub fn files(&self) -> impl ExactSizeIterator<Item = (&std::path::Path, u64)> {
        self.files
            .iter()
            .map(|file| (file.path.as_path(), file.len))
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        ensure!(data.len() <= MAX_META, "файл .torrent больше 8 МиБ");
        let root = bencode::parse(data)?;
        let info = root.require(b"info")?;
        let mut trackers = Vec::new();
        if let Some(tiers) = root.get(b"announce-list").and_then(|node| node.list().ok()) {
            for tier in tiers {
                if let Ok(urls) = tier.list() {
                    for node in urls {
                        if let Ok(value) = node.string() {
                            add_tracker(&mut trackers, value);
                        }
                    }
                }
            }
        }
        if let Some(value) = root.get(b"announce").and_then(|node| node.string().ok()) {
            add_tracker(&mut trackers, value);
        }
        Self::from_info(&data[info.span.clone()], trackers)
    }

    pub(crate) fn from_info(data: &[u8], trackers: Vec<Url>) -> Result<Self> {
        let info = bencode::parse(data)?;
        let name = component(
            info.get(b"name.utf-8")
                .or_else(|| info.get(b"name"))
                .context("отсутствует имя торрента")?
                .string()?,
        )?;
        let piece_length = usize::try_from(info.require(b"piece length")?.int()?)?;
        ensure!(
            (1..=16 * 1024 * 1024).contains(&piece_length),
            "недопустимый размер части"
        );
        let hashes = info
            .require(b"pieces")
            .context("поддерживаются метаданные BitTorrent v1")?
            .bytes()?;
        ensure!(hashes.len() % 20 == 0, "неполный SHA-1 в списке частей");

        let mut files = Vec::new();
        let mut length = 0u64;
        let mut paths = HashMap::new();
        if let Some(entries) = info.get(b"files") {
            ensure!(
                info.get(b"length").is_none(),
                "указаны одновременно length и files"
            );
            let entries = entries.list()?;
            // Metadata size and the bencode complexity budget bound this list.
            // Its length is independent of the number of open file handles.
            ensure!(!entries.is_empty(), "список файлов торрента пуст");
            for entry in entries {
                let parts = entry
                    .get(b"path.utf-8")
                    .or_else(|| entry.get(b"path"))
                    .context("отсутствует путь файла")?
                    .list()?;
                ensure!(
                    !parts.is_empty() && parts.len() <= 32,
                    "недопустимая глубина пути"
                );
                let mut path = PathBuf::from(&name);
                let mut key = String::new();
                for (index, part) in parts.iter().enumerate() {
                    let part = component(part.string()?)?;
                    let is_file = index + 1 == parts.len();
                    key.push('/');
                    key.push_str(&part.to_uppercase());
                    path.push(part);
                    if let Some((previous, previous_file)) = paths.get(&key) {
                        ensure!(
                            previous == &path && !is_file && !previous_file,
                            "конфликт путей в торренте"
                        );
                    } else {
                        paths.insert(key.clone(), (path.clone(), is_file));
                    }
                }
                let len = file_length(entry)?;
                files.push(FileSpec {
                    path,
                    offset: length,
                    len,
                });
                length = length.checked_add(len).context("слишком большой торрент")?;
            }
        } else {
            length = file_length(&info)?;
            files.push(FileSpec {
                path: PathBuf::from(&name),
                offset: 0,
                len: length,
            });
        }
        ensure!(
            length.div_ceil(piece_length as u64) == (hashes.len() / 20) as u64,
            "число частей не соответствует размеру файлов"
        );
        Ok(Self {
            hash: sha1(data),
            name,
            length,
            trackers,
            private: info.get(b"private").and_then(|node| node.int().ok()) == Some(1),
            info: data.to_vec(),
            files,
            piece_length,
            pieces: hashes
                .chunks_exact(20)
                .map(|bytes| bytes.try_into().unwrap())
                .collect(),
        })
    }

    pub(crate) fn piece_size(&self, index: usize) -> usize {
        (self.length - index as u64 * self.piece_length as u64).min(self.piece_length as u64)
            as usize
    }
}

fn file_length(node: &Node<'_>) -> Result<u64> {
    Ok(u64::try_from(node.require(b"length")?.int()?)?)
}

fn component(name: &str) -> Result<String> {
    ensure!(
        !name.is_empty()
            && name.encode_utf16().count() <= 255
            && !name.ends_with([' ', '.'])
            && !name
                .chars()
                .any(|c| c.is_control() || "<>:\"/\\|?*~".contains(c)),
        "небезопасное имя в торренте: {name:?}"
    );
    let stem = name.split('.').next().unwrap().trim_end().to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "CLOCK$"]
        .contains(&stem.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|tail| tail.chars().count() == 1 && "0123456789¹²³".contains(tail))
        });
    ensure!(!device, "имя устройства Windows в торренте: {name:?}");
    Ok(name.to_owned())
}

pub(crate) fn add_tracker(trackers: &mut Vec<Url>, value: &str) {
    if trackers.len() < 32
        && let Ok(mut url) = Url::parse(value)
        && matches!(url.scheme(), "http" | "https" | "udp")
        && url.host().is_some()
    {
        url.set_fragment(None);
        if !trackers.contains(&url) {
            trackers.push(url);
        }
    }
}

#[derive(Debug)]
pub struct Magnet {
    pub hash: Hash,
    pub name: String,
    pub trackers: Vec<Url>,
    pub(crate) peers: Vec<std::net::SocketAddr>,
}

impl Magnet {
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(text.len() <= 64 * 1024, "слишком длинная magnet-ссылка");
        let uri = Url::parse(text.trim())?;
        ensure!(uri.scheme() == "magnet", "ожидалась magnet-ссылка");
        let mut hash = None;
        let mut name = None;
        let mut trackers = Vec::new();
        let mut peers = Vec::new();
        for (key, value) in uri.query_pairs() {
            match key.as_ref() {
                "xt" if value.starts_with("urn:btih:") => {
                    let value = decode_hash(&value[9..])?;
                    ensure!(
                        hash.is_none_or(|previous| previous == value),
                        "разные btih в magnet-ссылке"
                    );
                    hash = Some(value);
                }
                "dn" => {
                    name = Some(
                        value
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(200)
                            .collect(),
                    )
                }
                "tr" => add_tracker(&mut trackers, &value),
                "x.pe" if peers.len() < 32 => {
                    peers.extend(value.parse::<std::net::SocketAddr>().ok())
                }
                _ => {}
            }
        }
        let hash =
            hash.context("magnet-ссылка должна содержать идентификатор BitTorrent v1 (btih)")?;
        Ok(Self {
            hash,
            name: name
                .filter(|value: &String| !value.is_empty())
                .unwrap_or_else(|| hex(&hash)),
            trackers,
            peers,
        })
    }
}

pub fn hex(hash: &Hash) -> String {
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hash(value: &str) -> Result<Hash> {
    let mut hash = [0; 20];
    ensure!(value.is_ascii(), "некорректный btih");
    if value.len() == 40 {
        for (index, byte) in hash.iter_mut().enumerate() {
            let pair = &value[index * 2..index * 2 + 2];
            ensure!(
                pair.bytes().all(|b| b.is_ascii_hexdigit()),
                "некорректный btih"
            );
            *byte = u8::from_str_radix(pair, 16)?;
        }
    } else {
        ensure!(value.len() == 32, "некорректная длина btih");
        let mut bits = 0;
        let mut buffer = 0u16;
        let mut output = hash.iter_mut();
        for byte in value.bytes().map(|byte| byte.to_ascii_uppercase()) {
            let digit = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'2'..=b'7' => byte - b'2' + 26,
                _ => anyhow::bail!("некорректный base32 в btih"),
            };
            buffer = (buffer << 5) | u16::from(digit);
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                *output.next().unwrap() = (buffer >> bits) as u8;
            }
        }
    }
    Ok(hash)
}
