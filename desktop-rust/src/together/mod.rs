//! Metrolist Listen Together. Protocol reference: shared/listentogether (GPL-3.0).
mod transport;
mod ui;
mod wire;
use super::{Desktop, Track, studio};
use eframe::egui;
use prost::Message;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wire::*;
const DEFAULT_SERVER: &str = "wss://metroserverx.meowery.eu/ws";
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    name: String,
    server: String,
    blocked: std::collections::BTreeSet<String>,
    auto_join: bool,
    auto_suggest: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            name: String::new(),
            server: DEFAULT_SERVER.into(),
            blocked: Default::default(),
            auto_join: false,
            auto_suggest: false,
        }
    }
}
#[derive(Default)]
pub struct Session {
    connection: Option<transport::Connection>,
    intent: Option<Packet>,
    token: String,
    endpoint: Option<url::Url>,
    retries: u8,
    retry_at: Option<Instant>,
    pub proposed: Option<Track>,
    join: bool,
    settings: bool,
    settings_subpage: Option<ui::SettingsSubpage>,
    username_draft: Option<String>,
    input: String,
    code: String,
    me: String,
    host: String,
    members: Vec<Member>,
    requests: Vec<Pair>,
    suggestions: Vec<Suggestion>,
    notice: String,
    clock_offset: i64,
    remote: Sync,
    ready: bool,
    last: Option<Snapshot>,
    tick: Option<Instant>,
    last_sync: Option<Instant>,
}
struct Snapshot {
    id: String,
    playing: bool,
    position: u64,
    at: Instant,
    queue: Vec<String>,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn invitation(text: &str) -> Option<String> {
    let raw = text.trim();
    let code = if let Ok(url) = url::Url::parse(raw) {
        match (url.scheme(), url.host_str(), url.path().trim_matches('/')) {
            ("https", Some("metrolist.cc"), "listen") => {
                url.query_pairs().find(|(k, _)| k == "code")?.1.into_owned()
            }
            ("metrolist", Some("listen-together"), path) => path.to_owned(),
            _ => return None,
        }
    } else {
        raw.to_owned()
    };
    (code.len() == 8 && code.bytes().all(|c| c.is_ascii_alphanumeric()))
        .then(|| code.to_ascii_uppercase())
}
impl Session {
    pub fn requires_approval(&self, t: &Track) -> bool {
        self.guest() && self.remote.track.as_ref().is_none_or(|s| s.id != t.id)
    }
    fn hosting(&self) -> bool {
        !self.me.is_empty() && self.me == self.host
    }
    pub fn guest(&self) -> bool {
        !self.me.is_empty() && !self.hosting()
    }
    fn clock(&self) -> u64 {
        now().saturating_add_signed(self.clock_offset)
    }
    fn leave(&mut self, message: &str) {
        *self = Self {
            join: self.join,
            input: std::mem::take(&mut self.input),
            notice: message.into(),
            ..Default::default()
        };
    }
    fn send(&mut self, p: Packet) {
        if let Some(c) = &self.connection
            && c.out.try_send(p).is_err()
        {
            self.leave("Connection interrupted. Please rejoin.");
        }
    }
    fn disconnected(&mut self, ctx: &egui::Context, reason: &str) {
        if self.token.is_empty() || self.retries >= 5 || self.endpoint.is_none() {
            self.leave(reason);
            return;
        }
        self.connection = None;
        self.intent = None;
        let delay = Duration::from_secs(1 << self.retries);
        self.retries += 1;
        self.retry_at = Some(Instant::now() + delay);
        self.notice = format!("Reconnecting… {}/5", self.retries);
        ctx.request_repaint_after(delay);
    }
    fn respond(&mut self, kind: &str, id: &str) {
        self.send(Packet::pair(kind, id, ""));
    }
    pub fn suggest(&mut self, track: &Track) {
        if self.guest() && self.connection.is_some() {
            self.notice = "Suggestion sent".into();
            self.send(Packet::new(
                "suggest_track",
                Suggest {
                    song: Some(Song::local(track)),
                },
            ));
        }
    }
    fn connect(&mut self, ctx: &egui::Context, opt: &Options, create: bool) {
        let name = opt.name.trim();
        if name.is_empty() {
            self.notice = "Enter a display name".into();
            return;
        }
        let Ok(url) = transport::endpoint(&opt.server) else {
            self.notice = "Enter a valid secure server URL in Settings".into();
            return;
        };
        let packet = if create {
            Packet::pair("create_room", name, "")
        } else if let Some(code) = invitation(&self.input) {
            Packet::pair("join_room", &code, name)
        } else {
            self.notice = "Use an eight-character room code or invitation link".into();
            return;
        };
        self.leave("Connecting…");
        self.join = !create;
        self.intent = Some(packet);
        self.endpoint = Some(url.clone());
        self.connection = Some(transport::Connection::open(ctx.clone(), url));
    }
    fn receive(&mut self, p: Packet, opt: &Options) -> Result<Option<Track>, String> {
        let data = p.body.as_slice();
        macro_rules! read {
            ($ty:ty) => {
                <$ty>::decode(data).map_err(|_| "Invalid room response")?
            };
        }
        match p.kind.as_str() {
            "server_capabilities" => {
                let caps = read!(Capabilities);
                if !caps.protobuf {
                    return Err("Incompatible room server".into());
                }
                if let Some(intent) = self.intent.take() {
                    self.notice = if intent.kind == "reconnect" {
                        "Reconnecting…"
                    } else if intent.kind == "create_room" {
                        "Creating room…"
                    } else {
                        "Waiting for host approval… "
                    }
                    .into();
                    self.send(intent);
                }
            }
            "reconnected" if self.retries > 0 => {
                let session = read!(Reconnected);
                if session.code != self.code || session.id != self.me {
                    return Err("Room session changed".into());
                }
                self.retries = 0;
                self.last = None;
                self.last_sync = None;
                return self.receive(
                    Packet::new(
                        "join_approved",
                        Joined {
                            code: session.code,
                            id: session.id,
                            token: self.token.clone(),
                            state: session.state,
                        },
                    ),
                    opt,
                );
            }
            "room_created" | "join_approved" => {
                let joined = read!(Joined);
                self.code = invitation(&joined.code).ok_or("Invalid room code")?;
                if joined.id.is_empty() || joined.token.is_empty() {
                    return Err("Invalid room session".into());
                }
                self.token = joined.token;
                self.me = joined.id;
                self.notice.clear();
                if p.kind == "room_created" {
                    self.host = self.me.clone();
                    self.members = vec![Member {
                        id: self.me.clone(),
                        name: opt.name.clone(),
                        host: true,
                        connected: true,
                    }];
                } else {
                    let room = joined.state.ok_or("Missing room state")?;
                    if room.code != self.code || room.host.is_empty() {
                        return Err("Invalid room state".into());
                    }
                    self.host = room.host;
                    self.members = room.users;
                    self.remote = Sync {
                        track: room.track,
                        playing: room.playing,
                        position: room.position,
                        updated: room.updated,
                        queue: room.queue,
                        revision: room.revision,
                        ..Default::default()
                    };
                    self.ready = true;
                }
            }
            "join_request" if self.hosting() => {
                let req = read!(Pair);
                if opt.blocked.contains(&req.second.trim().to_lowercase()) {
                    self.send(Packet::pair("reject_join", &req.first, "blocked_by_host"));
                } else if opt.auto_join {
                    self.respond("approve_join", &req.first);
                } else if self.requests.len() < 100
                    && !self.requests.iter().any(|r| r.first == req.first)
                {
                    self.requests.push(req);
                }
            }
            "user_joined" | "user_reconnected" | "user_left" | "user_disconnected"
            | "host_changed" => {
                let user = read!(Pair);
                self.requests.retain(|r| r.first != user.first);
                if p.kind == "user_left" {
                    self.members.retain(|m| m.id != user.first);
                } else if p.kind == "host_changed" {
                    self.host = user.first;
                    self.last = None;
                    self.ready = false;
                } else if let Some(m) = self.members.iter_mut().find(|m| m.id == user.first) {
                    m.connected = p.kind != "user_disconnected";
                } else if self.members.len() < 500 {
                    self.members.push(Member {
                        id: user.first,
                        name: user.second,
                        host: false,
                        connected: true,
                    });
                }
            }
            "join_rejected" | "kicked" => {
                let reason = read!(Pair).first;
                return Err(if reason.is_empty() {
                    "Room access denied".into()
                } else {
                    reason
                });
            }
            "error" => {
                let e = read!(Pair);
                let msg = if e.second.is_empty() {
                    e.first
                } else {
                    e.second
                };
                if self.me.is_empty() || self.retries > 0 {
                    return Err(msg);
                }
                self.notice = msg;
            }
            "server_restarting" => return Err("Server restarting. Please rejoin shortly.".into()),
            "pong" => {
                let pong = read!(Pong);
                let local = now();
                if local.abs_diff(pong.time) < 10000 && pong.sent.abs_diff(local) < 3600000 {
                    self.clock_offset = pong.sent as i64 - ((local + pong.time) / 2) as i64;
                }
            }
            "sync_state" if self.guest() => {
                let sync = read!(Sync);
                if sync.revision > self.remote.revision
                    || (sync.revision == self.remote.revision
                        && sync.updated >= self.remote.updated)
                {
                    self.ready |= sync.track.as_ref().map(|s| &s.id)
                        != self.remote.track.as_ref().map(|s| &s.id);
                    self.remote = sync;
                }
            }
            "sync_playback" if self.guest() => {
                let action = read!(Action);
                if (action.revision > 0 && action.revision < self.remote.revision)
                    || (action.revision == self.remote.revision
                        && action.time > 0
                        && action.time < self.remote.updated)
                {
                    return Ok(None);
                }
                let state = &mut self.remote;
                state.revision = state.revision.max(action.revision);
                match action.action.as_str() {
                    "change_track" => {
                        state.track = action.track;
                        state.playing = false;
                        self.ready = true;
                        if action.replace {
                            state.queue = action.queue;
                        }
                    }
                    "play" => state.playing = true,
                    "pause" => state.playing = false,
                    "seek" => (),
                    "sync_queue" => {
                        state.queue = action.queue;
                        return Ok(None);
                    }
                    "queue_add" => {
                        if let Some(track) = action.track
                            && state.queue.len() < 500
                        {
                            if action.next {
                                state.queue.insert(0, track)
                            } else {
                                state.queue.push(track);
                            }
                        }
                        return Ok(None);
                    }
                    "queue_clear" => {
                        state.queue.clear();
                        return Ok(None);
                    }
                    "skip_next" | "skip_prev" | "queue_remove" => {
                        self.respond("request_sync", "");
                        return Ok(None);
                    }
                    _ => return Ok(None),
                }
                state.position = action.position;
                state.updated = if action.time == 0 { now() } else { action.time };
            }
            "suggestion_received" if self.hosting() => {
                let request = read!(Suggestion);
                if request.song.as_ref().and_then(Song::track).is_some()
                    && self.suggestions.len() < 100
                {
                    if opt.auto_suggest {
                        self.respond("approve_suggestion", &request.id);
                    }
                    self.suggestions.push(request);
                }
            }
            "suggestion_approved" => {
                let id = read!(PairId).id;
                self.notice = "Suggestion accepted".into();
                if let Some(index) = self.suggestions.iter().position(|r| r.id == id) {
                    return Ok(self
                        .suggestions
                        .remove(index)
                        .song
                        .as_ref()
                        .and_then(Song::track));
                }
            }
            "suggestion_rejected" => {
                let id = read!(PairId).id;
                self.suggestions.retain(|s| s.id != id);
                self.notice = "Suggestion declined".into();
            }
            _ => (),
        }
        Ok(None)
    }
}
#[derive(Clone, PartialEq, Message)]
struct PairId {
    #[prost(string, tag = "1")]
    id: String,
}

impl Desktop {
    pub fn update_room(&mut self, ctx: &egui::Context) {
        if let Some(deadline) = self.room.retry_at {
            if deadline > Instant::now() {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
                return;
            }
            self.room.retry_at = None;
            if let Some(url) = self.room.endpoint.clone() {
                self.room.intent = Some(Packet::pair("reconnect", &self.room.token, ""));
                self.room.connection = Some(transport::Connection::open(ctx.clone(), url));
            }
        }
        if self.room.connection.is_none() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(180));
        for _ in 0..24 {
            let Some(link) = &self.room.connection else {
                return;
            };
            let packet = match link.events.try_recv() {
                Ok(value) => value,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => Err("Room disconnected".into()),
            };
            let packet = match packet {
                Ok(p) => p,
                Err(e) => {
                    self.room.disconnected(ctx, &e);
                    return;
                }
            };
            match self.room.receive(packet, &self.preferences.together) {
                Ok(Some(track)) => self.queue.push_back(super::QueuedTrack {
                    track,
                    explicit: true,
                }),
                Ok(None) => (),
                Err(e) => {
                    self.room.leave(&e);
                    return;
                }
            }
        }
        if self.room.retries > 0 {
            return;
        }
        if self
            .room
            .tick
            .is_some_and(|t| t.elapsed() < Duration::from_millis(140))
        {
            return;
        }
        self.room.tick = Some(Instant::now());
        if self.room.guest() {
            if self
                .room
                .last_sync
                .is_none_or(|at| at.elapsed() > Duration::from_secs(25))
            {
                self.room.respond("request_sync", "");
                self.room.last_sync = Some(Instant::now());
            }
            let Some(track) = self.room.remote.track.as_ref().and_then(Song::track) else {
                return;
            };
            if self.current_track.as_ref().map(|t| &t.id) != Some(&track.id) {
                if self.play_track(track) {
                    self.room.ready = true;
                } else {
                    self.room.leave("Unable to play the room track");
                }
                return;
            }
            if !self.active || self.playback_started.is_none() {
                return;
            }
            let Some(player) = self.player.as_ref() else {
                return;
            };
            let state = &self.room.remote;
            let elapsed = if state.playing && state.updated > 0 {
                self.room.clock().saturating_sub(state.updated)
            } else {
                0
            };
            let target = state.position.saturating_add(elapsed) as f64 / 1000.;
            let position = player.number(c"time-pos").unwrap_or_default();
            let paused = player.flag(c"pause");
            if paused == Some(state.playing) {
                let _ = player.command(&["set", "pause", if state.playing { "no" } else { "yes" }]);
            }
            if (target - position).abs() > if self.room.ready { 0.25 } else { 1.5 }
                && target
                    < player
                        .number(c"duration")
                        .filter(|d| *d > 0.)
                        .unwrap_or(86400.)
            {
                self.seek_local(target);
            }
            if self.room.ready {
                self.room.send(Packet::new(
                    "buffer_ready",
                    Ready {
                        id: track.id,
                        revision: self.room.remote.revision,
                    },
                ));
                self.room.ready = false;
            }
        } else if self.room.hosting() {
            self.publish_playback();
        }
    }
    fn publish_playback(&mut self) {
        let Some(track) = &self.current_track else {
            if self.room.last.take().is_some() {
                self.room.send(Packet::new(
                    "playback_action",
                    Action {
                        action: "pause".into(),
                        ..Default::default()
                    },
                ));
            }
            return;
        };
        if self.active && self.playback_started.is_none() {
            return;
        }
        let Some(player) = self.player.as_ref() else {
            return;
        };
        let playing = self.active && player.flag(c"pause") == Some(false);
        let position = (player.number(c"time-pos").unwrap_or_default() * 1000.) as u64;
        let queue: Vec<_> = self
            .queue
            .iter()
            .take(50)
            .map(|e| e.track.id.clone())
            .collect();
        let last = self.room.last.as_ref();
        let changed = last.is_none_or(|old| old.id != track.id);
        let transport = last.is_none_or(|old| old.playing != playing);
        let seek = last.is_some_and(|old| {
            let elapsed = if old.playing {
                old.at.elapsed().as_millis() as u64
            } else {
                0
            };
            old.position.saturating_add(elapsed).abs_diff(position) > 900
        });
        let queue_changed = last.is_none_or(|old| old.queue != queue);
        if !changed && !transport && !seek && !queue_changed {
            return;
        }
        let captured = self.room.clock();
        if changed || queue_changed {
            let upcoming = self
                .queue
                .iter()
                .take(50)
                .map(|e| Song::local(&e.track))
                .collect();
            self.room.send(Packet::new(
                "playback_action",
                Action {
                    action: if changed {
                        "change_track"
                    } else {
                        "sync_queue"
                    }
                    .into(),
                    id: track.id.clone(),
                    position,
                    track: changed.then(|| Song::local(track)),
                    queue: upcoming,
                    replace: true,
                    captured,
                    ..Default::default()
                },
            ));
        }
        if changed || transport || seek {
            self.room.send(Packet::new(
                "playback_action",
                Action {
                    action: if !changed && !transport {
                        "seek"
                    } else if playing {
                        "play"
                    } else {
                        "pause"
                    }
                    .into(),
                    id: track.id.clone(),
                    position,
                    captured,
                    ..Default::default()
                },
            ));
        }
        self.room.last = Some(Snapshot {
            id: track.id.clone(),
            playing,
            position,
            at: Instant::now(),
            queue,
        });
    }
}

#[cfg(test)]
mod tests;
