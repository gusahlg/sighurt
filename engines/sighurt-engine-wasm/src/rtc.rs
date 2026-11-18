//! Host-side WebRTC: peer connections, data channels, media tracks, and signaling.
//!
//! Guests call [`register_rtc_functions`] imports from the `oxide` module to create
//! peer-to-peer connections with SDP offer/answer exchange, ICE candidate trickle,
//! data channel messaging, and media track attachment. A lightweight HTTP-based
//! signaling client is included for bootstrapping connections.
//!
//! What a guest, or a remote peer, can make the host keep is bounded: at most [`MAX_PEERS`]
//! peers, and per peer [`MAX_CHANNELS`] data channels, [`MAX_PENDING`] tracks and ICE
//! candidates waiting for the guest, and [`MAX_QUEUED_MESSAGES`] received messages of
//! [`MAX_QUEUED_BYTES`] together, within the document's budget of buffered bytes
//! ([`NetBytes`]). Past these, a remote peer's channels are closed and its messages and tracks
//! dropped.
//!
//! Every call that waits for WebRTC (creating a peer, SDP, ICE, sending, opening a channel or
//! a track) is bounded by [`RTC_TIMEOUT`] and counts as a wait of the guest's call (see
//! [`Budget::wait`](crate::engine::Budget::wait)); signaling requests follow the document's
//! [`NetPolicy`], carry its `Origin`, and are bounded by [`SIGNAL_TIMEOUT`] and
//! [`MAX_SIGNAL_BYTES`]. Peer connections run on the runtime's shared network runtime
//! ([`crate::net::Net`]) and are closed with the document. The ICE servers and candidates a
//! guest names are WebRTC's to reach, outside this policy.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io::Read;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use wasmtime::{Caller, Linker};
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_init::RTCDataChannelInit;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
use webrtc::track::track_local::TrackLocal;

use crate::capabilities::{
    guest_bytes, guest_str, next_handle, with, with_started, write_prefix, ConsoleLevel, HostState,
};
use crate::engine::Wait;
use crate::net::{Held, Net, NetBytes, NetPolicy, HTTP};

/// Most peers a guest may have.
pub const MAX_PEERS: usize = 64;
/// Most data channels one peer may have.
pub const MAX_CHANNELS: usize = 256;
/// Most tracks and ICE candidates of one peer waiting for the guest.
pub const MAX_PENDING: usize = 256;
/// Most received messages of one peer waiting for the guest, and most bytes of them.
pub const MAX_QUEUED_MESSAGES: usize = 4096;
pub const MAX_QUEUED_BYTES: usize = 16 * 1024 * 1024;
/// Longest one call into WebRTC may wait.
pub const RTC_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest one signaling request may take.
pub const SIGNAL_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest signaling message received.
pub const MAX_SIGNAL_BYTES: u64 = 1024 * 1024;

/// Incoming message queued by a data channel's on_message callback.
struct IncomingMessage {
    channel_id: u32,
    is_binary: bool,
    data: Vec<u8>,
}

/// Metadata about a remotely-created data channel that the guest hasn't accepted yet.
struct PendingChannel {
    channel_id: u32,
    label: String,
}

/// Metadata about a remote media track received via `on_track`.
struct PendingTrack {
    kind: u32,
    id: String,
    stream_id: String,
}

/// Per-peer state: the connection object plus event queues polled by the guest.
struct PeerState {
    conn: Arc<RTCPeerConnection>,
    data_channels: Arc<Mutex<HashMap<u32, Arc<RTCDataChannel>>>>,
    incoming_messages: Arc<Mutex<Incoming>>,
    pending_channels: Arc<Mutex<VecDeque<PendingChannel>>>,
    pending_tracks: Arc<Mutex<VecDeque<PendingTrack>>>,
    ice_candidates: Arc<Mutex<VecDeque<String>>>,
    connection_state: Arc<Mutex<u32>>,
    /// Next id for a data channel (ours or the remote peer's) or track.
    next_channel_id: Arc<AtomicU32>,
}

/// Received messages the guest hasn't read, and the bytes they hold of the document's budget.
struct Incoming {
    messages: VecDeque<IncomingMessage>,
    held: Held,
}

/// Queues `item` unless `queue` holds [`MAX_PENDING`] already.
fn push_pending<T>(queue: &Mutex<VecDeque<T>>, item: T) {
    let mut queue = queue.lock().unwrap();
    if queue.len() < MAX_PENDING {
        queue.push_back(item);
    }
}

/// HTTP-based signaling session for bootstrapping peer connections.
struct SignalingSession {
    base_url: String,
    room: String,
}

/// All RTC state for a tab. Lazily initialised on first `api_rtc_*` call.
pub struct RtcState {
    net: Arc<Net>,
    policy: NetPolicy,
    bytes: NetBytes,
    peers: HashMap<u32, PeerState>,
    last_peer_id: u32,
    signaling: Option<SignalingSession>,
}

/// Connection state constants exposed to guests.
const STATE_NEW: u32 = 0;
const STATE_CONNECTING: u32 = 1;
const STATE_CONNECTED: u32 = 2;
const STATE_DISCONNECTED: u32 = 3;
const STATE_FAILED: u32 = 4;
const STATE_CLOSED: u32 = 5;

fn map_connection_state(s: RTCPeerConnectionState) -> u32 {
    match s {
        RTCPeerConnectionState::New => STATE_NEW,
        RTCPeerConnectionState::Connecting => STATE_CONNECTING,
        RTCPeerConnectionState::Connected => STATE_CONNECTED,
        RTCPeerConnectionState::Disconnected => STATE_DISCONNECTED,
        RTCPeerConnectionState::Failed => STATE_FAILED,
        RTCPeerConnectionState::Closed => STATE_CLOSED,
        _ => STATE_NEW,
    }
}

/// Queues the messages arriving on `dc` for the guest as coming from `channel_id`, while
/// there is room.
fn deliver_messages(dc: &RTCDataChannel, channel_id: u32, queue: Arc<Mutex<Incoming>>) {
    dc.on_message(Box::new(move |msg: DataChannelMessage| {
        let mut queue = queue.lock().unwrap();
        let bytes = queue.held.get() + msg.data.len();
        if queue.messages.len() < MAX_QUEUED_MESSAGES
            && bytes <= MAX_QUEUED_BYTES
            && queue.held.try_add(msg.data.len())
        {
            queue.messages.push_back(IncomingMessage {
                channel_id,
                is_binary: !msg.is_string,
                data: msg.data.to_vec(),
            });
        }
        Box::pin(async {})
    }));
}

impl RtcState {
    pub fn new(net: Arc<Net>, policy: NetPolicy, bytes: NetBytes) -> Self {
        Self {
            net,
            policy,
            bytes,
            peers: HashMap::new(),
            last_peer_id: 0,
            signaling: None,
        }
    }

    /// The state of `host`'s document; `None` when the network can't be used.
    pub fn of(host: &HostState) -> Option<Self> {
        Some(Self::new(
            host.shared_net()?,
            host.net_policy(),
            host.net_bytes(),
        ))
    }

    /// Runs `f` on the network runtime, for at most [`RTC_TIMEOUT`].
    fn block_on<T, E: Into<anyhow::Error>>(
        &self,
        f: impl Future<Output = Result<T, E>>,
    ) -> Result<T> {
        self.net
            .runtime()
            // The timer is made inside the runtime, which drives it.
            .block_on(async { tokio::time::timeout(RTC_TIMEOUT, f).await })
            .map_err(|_| anyhow::anyhow!("no answer within {} s", RTC_TIMEOUT.as_secs()))?
            .map_err(Into::into)
    }

    fn peer(&self, peer_id: u32) -> Result<&PeerState> {
        self.peers
            .get(&peer_id)
            .ok_or_else(|| anyhow::anyhow!("unknown peer"))
    }

    fn create_peer(&mut self, stun_urls: Vec<String>) -> Result<u32> {
        anyhow::ensure!(self.peers.len() < MAX_PEERS, "{MAX_PEERS} peers open");
        let urls = if stun_urls.is_empty() {
            vec!["stun:stun.l.google.com:19302".to_string()]
        } else {
            stun_urls
        };
        let config = RTCConfiguration {
            ice_servers: vec![RTCIceServer {
                urls,
                ..Default::default()
            }],
            ..Default::default()
        };

        let conn = Arc::new(self.block_on(async {
            let mut me = MediaEngine::default();
            me.register_default_codecs()?;
            let registry = register_default_interceptors(Registry::new(), &mut me)?;
            let api = APIBuilder::new()
                .with_media_engine(me)
                .with_interceptor_registry(registry)
                .build();
            api.new_peer_connection(config).await
        })?);
        let peer = PeerState {
            conn: conn.clone(),
            data_channels: Default::default(),
            incoming_messages: Arc::new(Mutex::new(Incoming {
                messages: VecDeque::new(),
                held: Held::new(self.bytes.clone()),
            })),
            pending_channels: Default::default(),
            pending_tracks: Default::default(),
            ice_candidates: Default::default(),
            connection_state: Arc::new(Mutex::new(STATE_NEW)),
            next_channel_id: Arc::new(AtomicU32::new(1)),
        };

        let state = peer.connection_state.clone();
        conn.on_peer_connection_state_change(Box::new(move |s| {
            *state.lock().unwrap() = map_connection_state(s);
            Box::pin(async {})
        }));

        let ice = peer.ice_candidates.clone();
        conn.on_ice_candidate(Box::new(move |c| {
            if let Some(candidate) = c {
                if let Ok(json) = serde_json::to_string(&candidate.to_json().unwrap_or_default()) {
                    push_pending(&ice, json);
                }
            }
            Box::pin(async {})
        }));

        // Data channels the remote peer opens.
        let pending = peer.pending_channels.clone();
        let messages = peer.incoming_messages.clone();
        let channels = peer.data_channels.clone();
        let next_id = peer.next_channel_id.clone();
        conn.on_data_channel(Box::new(move |dc| {
            let mut open = channels.lock().unwrap();
            if open.len() >= MAX_CHANNELS {
                drop(open);
                return Box::pin(async move {
                    let _ = dc.close().await;
                });
            }
            let channel_id = next_id.fetch_add(1, Ordering::Relaxed);
            pending.lock().unwrap().push_back(PendingChannel {
                channel_id,
                label: dc.label().to_string(),
            });
            deliver_messages(&dc, channel_id, messages.clone());
            open.insert(channel_id, dc);
            Box::pin(async {})
        }));

        let tracks = peer.pending_tracks.clone();
        conn.on_track(Box::new(move |track, _receiver, _transceiver| {
            let kind = match track.kind() {
                webrtc::rtp_transceiver::rtp_codec::RTPCodecType::Audio => 0,
                webrtc::rtp_transceiver::rtp_codec::RTPCodecType::Video => 1,
                _ => 2,
            };
            let track = PendingTrack {
                kind,
                id: track.id().to_string(),
                stream_id: track.stream_id().to_string(),
            };
            push_pending(&tracks, track);
            Box::pin(async {})
        }));

        let peer_id = next_handle(&mut self.last_peer_id);
        self.peers.insert(peer_id, peer);
        Ok(peer_id)
    }

    fn close_peer(&mut self, peer_id: u32) -> bool {
        let Some(peer) = self.peers.remove(&peer_id) else {
            return false;
        };
        let _ = self.block_on(peer.conn.close());
        true
    }

    /// Creates an offer, or an answer, and makes it the local description.
    fn create_sdp(&self, peer_id: u32, answer: bool) -> Result<String> {
        let conn = &self.peer(peer_id)?.conn;
        let sdp = self.block_on(async {
            if answer {
                conn.create_answer(None).await
            } else {
                conn.create_offer(None).await
            }
        })?;
        self.block_on(conn.set_local_description(sdp.clone()))?;
        Ok(sdp.sdp)
    }

    fn set_description(&self, peer_id: u32, sdp: &str, is_offer: bool, remote: bool) -> Result<()> {
        let conn = &self.peer(peer_id)?.conn;
        let desc = if is_offer {
            RTCSessionDescription::offer(sdp.to_string())?
        } else {
            RTCSessionDescription::answer(sdp.to_string())?
        };
        if remote {
            self.block_on(conn.set_remote_description(desc))?;
        } else {
            self.block_on(conn.set_local_description(desc))?;
        }
        Ok(())
    }

    fn add_ice_candidate(&self, peer_id: u32, candidate_json: &str) -> Result<()> {
        let conn = &self.peer(peer_id)?.conn;
        let init: RTCIceCandidateInit = serde_json::from_str(candidate_json)?;
        self.block_on(conn.add_ice_candidate(init))?;
        Ok(())
    }

    fn connection_state(&self, peer_id: u32) -> u32 {
        self.peers
            .get(&peer_id)
            .map(|p| *p.connection_state.lock().unwrap())
            .unwrap_or(STATE_CLOSED)
    }

    fn poll_ice_candidate(&self, peer_id: u32) -> Option<String> {
        let peer = self.peers.get(&peer_id)?;
        peer.ice_candidates.lock().unwrap().pop_front()
    }

    fn create_data_channel(&self, peer_id: u32, label: &str, ordered: bool) -> Result<u32> {
        let peer = self.peer(peer_id)?;
        let open = peer.data_channels.lock().unwrap().len();
        anyhow::ensure!(open < MAX_CHANNELS, "{MAX_CHANNELS} data channels open");
        let options = (!ordered).then(|| RTCDataChannelInit {
            ordered: Some(false),
            ..Default::default()
        });
        let dc = self.block_on(peer.conn.create_data_channel(label, options))?;
        let channel_id = peer.next_channel_id.fetch_add(1, Ordering::Relaxed);
        deliver_messages(&dc, channel_id, peer.incoming_messages.clone());
        peer.data_channels.lock().unwrap().insert(channel_id, dc);
        Ok(channel_id)
    }

    fn send_data(&self, peer_id: u32, channel_id: u32, data: &[u8], is_binary: bool) -> Result<()> {
        let dc = self
            .peer(peer_id)?
            .data_channels
            .lock()
            .unwrap()
            .get(&channel_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("unknown channel"))?;
        if is_binary {
            self.block_on(dc.send(&bytes::Bytes::copy_from_slice(data)))?;
        } else {
            let text = String::from_utf8_lossy(data).to_string();
            self.block_on(dc.send_text(text))?;
        }
        Ok(())
    }

    /// The next message from `channel_id`, or from any channel when it is 0.
    fn recv(&self, peer_id: u32, channel_id: u32) -> Option<IncomingMessage> {
        let peer = self.peers.get(&peer_id)?;
        let mut queue = peer.incoming_messages.lock().unwrap();
        let pos = queue
            .messages
            .iter()
            .position(|m| channel_id == 0 || m.channel_id == channel_id)?;
        let message = queue.messages.remove(pos)?;
        queue.held.remove(message.data.len());
        Some(message)
    }

    fn poll_new_channel(&self, peer_id: u32) -> Option<PendingChannel> {
        let peer = self.peers.get(&peer_id)?;
        peer.pending_channels.lock().unwrap().pop_front()
    }

    fn poll_track(&self, peer_id: u32) -> Option<PendingTrack> {
        let peer = self.peers.get(&peer_id)?;
        peer.pending_tracks.lock().unwrap().pop_front()
    }

    fn add_track(&self, peer_id: u32, kind: u32) -> Result<u32> {
        let peer = self.peer(peer_id)?;
        let handle = peer.next_channel_id.fetch_add(1, Ordering::Relaxed);
        let (mime, name) = if kind == 0 {
            (webrtc::api::media_engine::MIME_TYPE_OPUS, "audio")
        } else {
            (webrtc::api::media_engine::MIME_TYPE_VP8, "video")
        };
        let track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: mime.to_string(),
                ..Default::default()
            },
            format!("track-{kind}-{handle}"),
            format!("sighurt-{name}"),
        ));
        self.block_on(
            peer.conn
                .add_track(track as Arc<dyn TrackLocal + Send + Sync>),
        )?;
        Ok(handle)
    }

    // ── Signaling helpers ───────────────────────────────────────────

    /// Uses the signaling server at `url`, if the policy allows it.
    fn signal_connect(&mut self, url: &str) -> Result<(), String> {
        let base = self.policy.check(url.trim_end_matches('/'), HTTP)?;
        self.signaling = Some(SignalingSession {
            base_url: base.as_str().trim_end_matches('/').to_string(),
            room: String::new(),
        });
        Ok(())
    }

    /// A signaling request to `url` (checked again: a room name is part of it).
    fn signal_request(
        &self,
        method: reqwest::Method,
        url: &str,
    ) -> Option<reqwest::blocking::RequestBuilder> {
        let url = self.policy.check(url, HTTP).ok()?;
        let client = crate::net::blocking_client(&self.policy).ok()?;
        let mut request = client.request(method, url).timeout(SIGNAL_TIMEOUT);
        if let Some(origin) = self.policy.origin() {
            request = request.header("Origin", origin);
        }
        Some(request)
    }

    fn signal_join_room(&mut self, room: &str) -> bool {
        let Some(sig) = &mut self.signaling else {
            return false;
        };
        sig.room = percent_encoding::utf8_percent_encode(room, percent_encoding::NON_ALPHANUMERIC)
            .to_string();
        let url = format!("{}/rooms/{}/join", sig.base_url, sig.room);
        if let Some(request) = self.signal_request(reqwest::Method::POST, &url) {
            let _ = request.send();
        }
        true
    }

    /// The URL to exchange signaling messages at.
    fn signal_endpoint(&self) -> Option<String> {
        let sig = self.signaling.as_ref()?;
        Some(if sig.room.is_empty() {
            format!("{}/signal", sig.base_url)
        } else {
            format!("{}/rooms/{}/signal", sig.base_url, sig.room)
        })
    }

    fn signal_send(&self, data: &[u8]) -> bool {
        let request = self
            .signal_endpoint()
            .and_then(|url| self.signal_request(reqwest::Method::POST, &url));
        request.is_some_and(|request| {
            request
                .header("Content-Type", "application/json")
                .body(data.to_vec())
                .send()
                .is_ok()
        })
    }

    /// The next signaling message, at most [`MAX_SIGNAL_BYTES`] of it.
    fn signal_recv(&self) -> Option<Vec<u8>> {
        let url = self.signal_endpoint()?;
        let resp = self
            .signal_request(reqwest::Method::GET, &url)?
            .send()
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let mut body = Vec::new();
        resp.take(MAX_SIGNAL_BYTES).read_to_end(&mut body).ok()?;
        Some(body)
    }
}

impl Drop for RtcState {
    /// The document is gone: its peers close, on the network runtime, without waiting here.
    fn drop(&mut self) {
        for (_, peer) in self.peers.drain() {
            self.net.runtime().spawn(async move {
                let _ = peer.conn.close().await;
            });
        }
    }
}

/// Runs `f` on the started RTC state, as a wait for the network (see
/// [`Budget::wait`](crate::engine::Budget::wait)); `None` before any peer was created, or once
/// the document is cancelled.
fn waiting<R>(state: &HostState, f: impl FnOnce(&mut RtcState) -> R) -> Option<R> {
    state
        .budget
        .wait(Wait::Host, || with(&state.rtc, f))
        .flatten()
}

/// The guest's code for an RTC call without a result: 0 on success, -1 before any peer was
/// created, -2 on failure (logged as `what`).
fn status(state: &HostState, what: &str, result: Option<Result<()>>) -> i32 {
    match result {
        Some(Ok(())) => 0,
        Some(Err(e)) => {
            state.log(ConsoleLevel::Error, format!("[RTC] {what}: {e}"));
            -2
        }
        None => -1,
    }
}

/// A handle from an RTC call, or 0 (logged as `what` when the call failed).
fn handle(state: &HostState, what: &str, result: Option<Result<u32>>) -> u32 {
    match result {
        Some(Ok(id)) => id,
        Some(Err(e)) => {
            state.log(ConsoleLevel::Error, format!("[RTC] {what}: {e}"));
            0
        }
        None => 0,
    }
}

/// Writes the answer of a polling RTC call: its length, 0 when there was nothing, -1 before
/// any peer was created, -4 when the buffer is outside guest memory.
fn write_polled(
    caller: &mut Caller<'_, HostState>,
    out_ptr: u32,
    out_cap: u32,
    item: Option<Option<Vec<u8>>>,
) -> i32 {
    match item {
        None => -1,
        Some(None) => 0,
        Some(Some(bytes)) => {
            write_prefix(caller, out_ptr, out_cap, &bytes).map_or(-4, |n| n as i32)
        }
    }
}

/// The most STUN servers a peer is given; the rest of the guest's list is ignored.
const MAX_ICE_SERVERS: usize = 8;

/// Register all `api_rtc_*` host functions on the given linker.
pub fn register_rtc_functions(linker: &mut Linker<HostState>) -> Result<()> {
    // ── Peer Connection ──────────────────────────────────────────

    linker.func_wrap(
        "oxide",
        "api_rtc_create_peer",
        |caller: Caller<'_, HostState>, stun_ptr: u32, stun_len: u32| -> u32 {
            let stun = guest_str(&caller, stun_ptr, stun_len).unwrap_or_default();
            let stun_urls: Vec<String> = stun
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|_| !stun.is_empty())
                .take(MAX_ICE_SERVERS)
                .collect();
            let state = caller.data();
            let created = state.budget.wait(Wait::Host, || {
                with_started(
                    &state.rtc,
                    || RtcState::of(state),
                    |r| r.create_peer(stun_urls),
                )
            });
            match created.flatten() {
                Some(Ok(id)) => {
                    state.log(ConsoleLevel::Log, format!("[RTC] Peer {id} created"));
                    id
                }
                Some(Err(e)) => {
                    state.log(ConsoleLevel::Error, format!("[RTC] Create peer: {e}"));
                    0
                }
                None => {
                    state.log(ConsoleLevel::Error, "[RTC] Init failed");
                    0
                }
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_close_peer",
        |caller: Caller<'_, HostState>, peer_id: u32| -> u32 {
            u32::from(waiting(caller.data(), |r| r.close_peer(peer_id)) == Some(true))
        },
    )?;

    // ── SDP Offer / Answer ───────────────────────────────────────

    for (name, what, answer) in [
        ("api_rtc_create_offer", "Offer", false),
        ("api_rtc_create_answer", "Answer", true),
    ] {
        linker.func_wrap(
            "oxide",
            name,
            move |mut caller: Caller<'_, HostState>,
                  peer_id: u32,
                  out_ptr: u32,
                  out_cap: u32|
                  -> i32 {
                let sdp = waiting(caller.data(), |r| r.create_sdp(peer_id, answer));
                match sdp {
                    Some(Ok(sdp)) => {
                        write_polled(&mut caller, out_ptr, out_cap, Some(Some(sdp.into_bytes())))
                    }
                    Some(Err(e)) => {
                        caller
                            .data()
                            .log(ConsoleLevel::Error, format!("[RTC] {what}: {e}"));
                        -2
                    }
                    None => -1,
                }
            },
        )?;
    }

    // ── SDP set local/remote ─────────────────────────────────────

    for (name, what, remote) in [
        ("api_rtc_set_local_description", "Set local desc", false),
        ("api_rtc_set_remote_description", "Set remote desc", true),
    ] {
        linker.func_wrap(
            "oxide",
            name,
            move |caller: Caller<'_, HostState>,
                  peer_id: u32,
                  sdp_ptr: u32,
                  sdp_len: u32,
                  is_offer: u32|
                  -> i32 {
                let sdp = guest_str(&caller, sdp_ptr, sdp_len).unwrap_or_default();
                let result = waiting(caller.data(), |r| {
                    r.set_description(peer_id, &sdp, is_offer != 0, remote)
                });
                status(caller.data(), what, result)
            },
        )?;
    }

    // ── ICE Candidates ───────────────────────────────────────────

    linker.func_wrap(
        "oxide",
        "api_rtc_add_ice_candidate",
        |caller: Caller<'_, HostState>, peer_id: u32, cand_ptr: u32, cand_len: u32| -> i32 {
            let candidate = guest_str(&caller, cand_ptr, cand_len).unwrap_or_default();
            let result = waiting(caller.data(), |r| r.add_ice_candidate(peer_id, &candidate));
            status(caller.data(), "Add ICE candidate", result)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_connection_state",
        |caller: Caller<'_, HostState>, peer_id: u32| -> u32 {
            with(&caller.data().rtc, |r| r.connection_state(peer_id)).unwrap_or(STATE_CLOSED)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_poll_ice_candidate",
        |mut caller: Caller<'_, HostState>, peer_id: u32, out_ptr: u32, out_cap: u32| -> i32 {
            let candidate = with(&caller.data().rtc, |r| {
                r.poll_ice_candidate(peer_id).map(String::into_bytes)
            });
            write_polled(&mut caller, out_ptr, out_cap, candidate)
        },
    )?;

    // ── Data Channels ────────────────────────────────────────────

    linker.func_wrap(
        "oxide",
        "api_rtc_create_data_channel",
        |caller: Caller<'_, HostState>,
         peer_id: u32,
         label_ptr: u32,
         label_len: u32,
         ordered: u32|
         -> u32 {
            let label = guest_str(&caller, label_ptr, label_len).unwrap_or_default();
            let result = waiting(caller.data(), |r| {
                r.create_data_channel(peer_id, &label, ordered != 0)
            });
            handle(caller.data(), "Create data channel", result)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_send",
        |caller: Caller<'_, HostState>,
         peer_id: u32,
         channel_id: u32,
         data_ptr: u32,
         data_len: u32,
         is_binary: u32|
         -> i32 {
            let data = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            let result = waiting(caller.data(), |r| {
                r.send_data(peer_id, channel_id, &data, is_binary != 0)
            });
            match status(caller.data(), "Send", result) {
                0 => data.len() as i32,
                code => code,
            }
        },
    )?;

    // api_rtc_recv(peer, channel, out_ptr, out_cap) -> i64: the next message (from any
    // channel when `channel` is 0) as `channel << 48 | is_binary << 32 | length`; 0 when there
    // is none, -1 before any peer was created, -4 when the buffer is outside guest memory.
    linker.func_wrap(
        "oxide",
        "api_rtc_recv",
        |mut caller: Caller<'_, HostState>,
         peer_id: u32,
         channel_id: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i64 {
            let msg = with(&caller.data().rtc, |r| r.recv(peer_id, channel_id));
            match msg {
                None => -1,
                Some(None) => 0,
                Some(Some(m)) => match write_prefix(&mut caller, out_ptr, out_cap, &m.data) {
                    Some(len) => {
                        ((u64::from(m.channel_id) << 48)
                            | (u64::from(m.is_binary) << 32)
                            | u64::from(len)) as i64
                    }
                    None => -4,
                },
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_poll_data_channel",
        |mut caller: Caller<'_, HostState>, peer_id: u32, out_ptr: u32, out_cap: u32| -> i32 {
            let channel = with(&caller.data().rtc, |r| {
                let ch = r.poll_new_channel(peer_id)?;
                Some(format!("{}:{}", ch.channel_id, ch.label).into_bytes())
            });
            write_polled(&mut caller, out_ptr, out_cap, channel)
        },
    )?;

    // ── Media Tracks ─────────────────────────────────────────────

    linker.func_wrap(
        "oxide",
        "api_rtc_add_track",
        |caller: Caller<'_, HostState>, peer_id: u32, kind: u32| -> u32 {
            let result = waiting(caller.data(), |r| r.add_track(peer_id, kind));
            handle(caller.data(), "Add track", result)
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_poll_track",
        |mut caller: Caller<'_, HostState>, peer_id: u32, out_ptr: u32, out_cap: u32| -> i32 {
            let track = with(&caller.data().rtc, |r| {
                let t = r.poll_track(peer_id)?;
                Some(format!("{}:{}:{}", t.kind, t.id, t.stream_id).into_bytes())
            });
            write_polled(&mut caller, out_ptr, out_cap, track)
        },
    )?;

    // ── Signaling ────────────────────────────────────────────────

    linker.func_wrap(
        "oxide",
        "api_rtc_signal_connect",
        |caller: Caller<'_, HostState>, url_ptr: u32, url_len: u32| -> u32 {
            let url = guest_str(&caller, url_ptr, url_len).unwrap_or_default();
            let state = caller.data();
            match with_started(
                &state.rtc,
                || RtcState::of(state),
                |r| r.signal_connect(&url),
            ) {
                None => {
                    state.log(ConsoleLevel::Error, "[RTC] Init failed");
                    return 0;
                }
                Some(Err(e)) => {
                    state.log(ConsoleLevel::Error, format!("[RTC] Signaling refused: {e}"));
                    return 0;
                }
                Some(Ok(())) => {}
            }
            let message = format!("[RTC] Signaling connected to {url}");
            state.log(ConsoleLevel::Log, message);
            1
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_signal_join_room",
        |caller: Caller<'_, HostState>, room_ptr: u32, room_len: u32| -> i32 {
            let room = guest_str(&caller, room_ptr, room_len).unwrap_or_default();
            match waiting(caller.data(), |r| r.signal_join_room(&room)) {
                Some(true) => 0,
                Some(false) => -2,
                None => -1,
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_signal_send",
        |caller: Caller<'_, HostState>, data_ptr: u32, data_len: u32| -> i32 {
            let data = guest_bytes(&caller, data_ptr, data_len).unwrap_or_default();
            match waiting(caller.data(), |r| r.signal_send(&data)) {
                Some(true) => 0,
                Some(false) => -2,
                None => -1,
            }
        },
    )?;

    linker.func_wrap(
        "oxide",
        "api_rtc_signal_recv",
        |mut caller: Caller<'_, HostState>, out_ptr: u32, out_cap: u32| -> i32 {
            let data = waiting(caller.data(), |r| r.signal_recv());
            write_polled(&mut caller, out_ptr, out_cap, data)
        },
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> RtcState {
        let policy = NetPolicy::for_page("file:///app.wasm", None);
        let bytes = NetBytes::with_limit(crate::net::MAX_DOCUMENT_BYTES);
        RtcState::new(Arc::new(Net::new().unwrap()), policy, bytes)
    }

    #[test]
    fn a_guest_has_a_bounded_number_of_peers() {
        let mut rtc = local();
        // Peers that are never connected: creating one touches no network.
        let stun = || vec!["stun:127.0.0.1:1".to_string()];
        for _ in 0..MAX_PEERS {
            rtc.create_peer(stun()).unwrap();
        }
        assert!(rtc.create_peer(stun()).is_err());
        assert!(rtc.close_peer(1));
        rtc.create_peer(stun()).unwrap();
    }

    #[test]
    fn pending_queues_are_bounded() {
        let queue = Mutex::new(VecDeque::new());
        for i in 0..MAX_PENDING + 10 {
            push_pending(&queue, i);
        }
        assert_eq!(queue.lock().unwrap().len(), MAX_PENDING);
    }

    #[test]
    fn signaling_follows_the_pages_policy() {
        let policy = NetPolicy::for_page("https://a.test/app.wasm", Some([1, 1, 1, 1].into()));
        let bytes = NetBytes::with_limit(1024);
        let mut rtc = RtcState::new(Arc::new(Net::new().unwrap()), policy, bytes);
        assert!(rtc.signal_connect("http://127.0.0.1:1/").is_err());
        assert!(rtc.signal_connect("file:///tmp/").is_err());
        assert!(rtc.signal_connect("https://signal.test/").is_ok());
        // A room name stays a path segment of that server.
        assert!(rtc.signal_join_room("../@127.0.0.1:1/x?y#z"));
        let url = rtc.signal_endpoint().unwrap();
        assert!(url.starts_with("https://signal.test/rooms/"), "{url}");
        assert_eq!(
            url::Url::parse(&url).unwrap().host_str(),
            Some("signal.test")
        );
    }

    /// A signaling server that sends more than [`MAX_SIGNAL_BYTES`] has the rest cut.
    #[test]
    fn signaling_messages_are_bounded() {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = std::io::Read::read(&mut socket, &mut request);
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
            let chunk = vec![b'x'; 64 * 1024];
            while socket.write_all(&chunk).is_ok() {}
        });
        let mut rtc = local();
        rtc.signal_connect(&format!("http://{address}")).unwrap();
        let message = rtc.signal_recv().unwrap();
        assert_eq!(message.len() as u64, MAX_SIGNAL_BYTES);
    }
}
