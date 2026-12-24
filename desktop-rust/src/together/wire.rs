// Field numbers mirror upstream PortableMessageCodec.kt. Omitted fields use proto3 defaults.
use super::*;
use prost::Message;
use std::io::Read;
#[derive(Clone, PartialEq, Message)]
pub struct Packet {
    #[prost(string, tag = "1")]
    pub kind: String,
    #[prost(bytes, tag = "2")]
    pub body: Vec<u8>,
    #[prost(bool, tag = "3")]
    pub compressed: bool,
    #[prost(uint64, tag = "4")]
    pub request: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Capabilities {
    #[prost(bool, tag = "1")]
    pub protobuf: bool,
    #[prost(bool, tag = "2")]
    pub compression: bool,
    #[prost(string, tag = "3")]
    pub version: String,
    #[prost(string, repeated, tag = "4")]
    pub features: Vec<String>,
    #[prost(bool, tag = "5")]
    pub host: bool,
}
#[derive(Clone, PartialEq, Message)]
pub struct Pair {
    #[prost(string, tag = "1")]
    pub first: String,
    #[prost(string, tag = "2")]
    pub second: String,
}
#[derive(Clone, PartialEq, Message)]
pub struct Joined {
    #[prost(string, tag = "1")]
    pub code: String,
    #[prost(string, tag = "2")]
    pub id: String,
    #[prost(string, tag = "3")]
    pub token: String,
    #[prost(message, optional, tag = "4")]
    pub state: Option<Room>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Room {
    #[prost(string, tag = "1")]
    pub code: String,
    #[prost(string, tag = "2")]
    pub host: String,
    #[prost(message, repeated, tag = "3")]
    pub users: Vec<Member>,
    #[prost(message, optional, tag = "4")]
    pub track: Option<Song>,
    #[prost(bool, tag = "5")]
    pub playing: bool,
    #[prost(uint64, tag = "6")]
    pub position: u64,
    #[prost(uint64, tag = "7")]
    pub updated: u64,
    #[prost(float, tag = "8")]
    pub volume: f32,
    #[prost(message, repeated, tag = "9")]
    pub queue: Vec<Song>,
    #[prost(uint64, tag = "10")]
    pub revision: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Member {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(bool, tag = "3")]
    pub host: bool,
    #[prost(bool, tag = "4")]
    pub connected: bool,
}
#[derive(Clone, PartialEq, Message)]
pub struct Song {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(string, tag = "2")]
    pub title: String,
    #[prost(string, tag = "3")]
    pub artist: String,
    #[prost(string, tag = "4")]
    pub album: String,
    #[prost(uint64, tag = "5")]
    pub duration: u64,
    #[prost(string, tag = "6")]
    pub cover: String,
}
#[derive(Clone, PartialEq, Message)]
pub struct Action {
    #[prost(string, tag = "1")]
    pub action: String,
    #[prost(string, tag = "2")]
    pub id: String,
    #[prost(uint64, tag = "3")]
    pub position: u64,
    #[prost(message, optional, tag = "4")]
    pub track: Option<Song>,
    #[prost(bool, tag = "5")]
    pub next: bool,
    #[prost(message, repeated, tag = "6")]
    pub queue: Vec<Song>,
    #[prost(string, tag = "7")]
    pub title: String,
    #[prost(float, tag = "8")]
    pub volume: f32,
    #[prost(uint64, tag = "9")]
    pub time: u64,
    #[prost(uint64, tag = "10")]
    pub revision: u64,
    #[prost(uint64, tag = "11")]
    pub captured: u64,
    #[prost(bool, tag = "12")]
    pub replace: bool,
    #[prost(string, tag = "13")]
    pub origin: String,
    #[prost(uint64, tag = "14")]
    pub sequence: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Sync {
    #[prost(message, optional, tag = "1")]
    pub track: Option<Song>,
    #[prost(bool, tag = "2")]
    pub playing: bool,
    #[prost(uint64, tag = "3")]
    pub position: u64,
    #[prost(uint64, tag = "4")]
    pub updated: u64,
    #[prost(message, repeated, tag = "5")]
    pub queue: Vec<Song>,
    #[prost(float, tag = "6")]
    pub volume: f32,
    #[prost(uint64, tag = "7")]
    pub revision: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Ready {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(uint64, tag = "2")]
    pub revision: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Ping {
    #[prost(uint64, tag = "1")]
    pub time: u64,
    #[prost(uint64, tag = "2")]
    pub sequence: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Pong {
    #[prost(uint64, tag = "1")]
    pub time: u64,
    #[prost(uint64, tag = "2")]
    pub receive: u64,
    #[prost(uint64, tag = "3")]
    pub sent: u64,
    #[prost(uint64, tag = "4")]
    pub sequence: u64,
}
#[derive(Clone, PartialEq, Message)]
pub struct Suggestion {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(string, tag = "2")]
    pub user: String,
    #[prost(string, tag = "3")]
    pub name: String,
    #[prost(message, optional, tag = "4")]
    pub song: Option<Song>,
}
#[derive(Clone, PartialEq, Message)]
pub struct Suggest {
    #[prost(message, optional, tag = "1")]
    pub song: Option<Song>,
}

impl Packet {
    pub fn new(kind: &str, body: impl Message) -> Self {
        Self {
            kind: kind.into(),
            body: body.encode_to_vec(),
            ..Default::default()
        }
    }
    pub fn pair(kind: &str, a: &str, b: &str) -> Self {
        Self::new(
            kind,
            Pair {
                first: a.into(),
                second: b.into(),
            },
        )
    }
    pub fn unpack(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 262144 {
            return Err("Room message too large".into());
        }
        let mut packet = Self::decode(bytes).map_err(|_| "Invalid room message")?;
        if packet.compressed {
            let mut data = Vec::new();
            flate2::read::GzDecoder::new(packet.body.as_slice())
                .take(2097153)
                .read_to_end(&mut data)
                .map_err(|_| "Invalid compressed message")?;
            if data.len() > 2097152 {
                return Err("Room payload too large".into());
            }
            packet.body = data;
            packet.compressed = false;
        }
        Ok(packet)
    }
}
impl Song {
    pub fn local(t: &Track) -> Self {
        Self {
            id: t.id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone().unwrap_or_default(),
            duration: t.duration_ms.unwrap_or_default(),
            cover: t.cover_url().unwrap_or_default().into_owned(),
        }
    }
    pub fn track(&self) -> Option<Track> {
        if !crate::catalog::valid_id(&self.id)
            || self.title.trim().is_empty()
            || self.title.len() > 2048
            || self.artist.len() > 2048
        {
            return None;
        }
        Some(Track {
            content: Default::default(),
            id: self.id.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: (!self.album.is_empty()).then(|| self.album.clone()),
            duration_ms: (self.duration > 0).then_some(self.duration),
            artwork: crate::catalog::valid_artwork_url(&self.cover).then(|| self.cover.clone()),
        })
    }
}

#[derive(Clone, PartialEq, Message)]
pub struct Reconnected {
    #[prost(string, tag = "1")]
    pub code: String,
    #[prost(string, tag = "2")]
    pub id: String,
    #[prost(message, optional, tag = "3")]
    pub state: Option<Room>,
    #[prost(bool, tag = "4")]
    pub host: bool,
}
