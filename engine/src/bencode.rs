use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, ops::Range};

pub(crate) struct Node<'a> {
    pub span: Range<usize>,
    pub value: Value<'a>,
}

pub(crate) enum Value<'a> {
    Int(i64),
    Bytes(&'a [u8]),
    List(Vec<Node<'a>>),
    Dict(BTreeMap<&'a [u8], Node<'a>>),
}

impl<'a> Node<'a> {
    pub fn dict(&self) -> Result<&BTreeMap<&'a [u8], Node<'a>>> {
        match &self.value {
            Value::Dict(value) => Ok(value),
            _ => bail!("ожидался словарь bencode"),
        }
    }

    pub fn get(&self, key: &[u8]) -> Option<&Node<'a>> {
        self.dict().ok()?.get(key)
    }

    pub fn require(&self, key: &[u8]) -> Result<&Node<'a>> {
        self.get(key)
            .with_context(|| format!("отсутствует поле {}", String::from_utf8_lossy(key)))
    }

    pub fn bytes(&self) -> Result<&'a [u8]> {
        match self.value {
            Value::Bytes(value) => Ok(value),
            _ => bail!("ожидалась строка bencode"),
        }
    }

    pub fn string(&self) -> Result<&'a str> {
        Ok(std::str::from_utf8(self.bytes()?)?)
    }

    pub fn int(&self) -> Result<i64> {
        match self.value {
            Value::Int(value) => Ok(value),
            _ => bail!("ожидалось число bencode"),
        }
    }

    pub fn list(&self) -> Result<&[Node<'a>]> {
        match &self.value {
            Value::List(value) => Ok(value),
            _ => bail!("ожидался список bencode"),
        }
    }
}

pub(crate) fn parse(data: &[u8]) -> Result<Node<'_>> {
    let node = prefix(data)?;
    ensure!(node.span.end == data.len(), "лишние данные после bencode");
    Ok(node)
}

pub(crate) fn prefix(data: &[u8]) -> Result<Node<'_>> {
    Parser {
        data,
        pos: 0,
        budget: 150_000,
    }
    .node(0)
}

struct Parser<'a> {
    data: &'a [u8],
    pos: usize,
    budget: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Result<u8> {
        self.data
            .get(self.pos)
            .copied()
            .context("неполные данные bencode")
    }

    fn number(&mut self, end: u8, signed: bool) -> Result<i64> {
        let start = self.pos;
        if signed && self.peek()? == b'-' {
            self.pos += 1;
        }
        let digits = self.pos;
        while self.peek()?.is_ascii_digit() {
            self.pos += 1;
            ensure!(self.pos - digits <= 19, "слишком длинное число bencode");
        }
        ensure!(
            self.pos > digits && self.peek()? == end,
            "некорректное число bencode"
        );
        ensure!(
            self.data[digits] != b'0' || self.pos - start == 1,
            "неканоническое число bencode"
        );
        let number = std::str::from_utf8(&self.data[start..self.pos])?.parse()?;
        self.pos += 1;
        Ok(number)
    }

    fn bytes(&mut self) -> Result<&'a [u8]> {
        let len = usize::try_from(self.number(b':', false)?)?;
        let end = self
            .pos
            .checked_add(len)
            .context("слишком длинная строка bencode")?;
        let result = self
            .data
            .get(self.pos..end)
            .context("неполная строка bencode")?;
        self.pos = end;
        Ok(result)
    }

    fn node(&mut self, depth: usize) -> Result<Node<'a>> {
        ensure!(
            depth < 64 && self.budget > 0,
            "bencode превышает предел сложности"
        );
        self.budget -= 1;
        let start = self.pos;
        let value = match self.peek()? {
            b'i' => {
                self.pos += 1;
                Value::Int(self.number(b'e', true)?)
            }
            b'l' => {
                self.pos += 1;
                let mut items = Vec::new();
                while self.peek()? != b'e' {
                    items.push(self.node(depth + 1)?);
                }
                self.pos += 1;
                Value::List(items)
            }
            b'd' => {
                self.pos += 1;
                let mut items = BTreeMap::new();
                while self.peek()? != b'e' {
                    let key = self.bytes()?;
                    let value = self.node(depth + 1)?;
                    ensure!(items.insert(key, value).is_none(), "повтор ключа bencode");
                }
                self.pos += 1;
                Value::Dict(items)
            }
            b'0'..=b'9' => Value::Bytes(self.bytes()?),
            _ => bail!("неизвестный тип bencode"),
        };
        Ok(Node {
            span: start..self.pos,
            value,
        })
    }
}

pub(crate) fn bytes(out: &mut Vec<u8>, value: &[u8]) {
    out.extend_from_slice(value.len().to_string().as_bytes());
    out.push(b':');
    out.extend_from_slice(value);
}
