//! The event sender, which is how Spotify's own players report what they streamed. A play counts
//! for the account, and shows up among its recently played, once a `RawCoreStream` for it lands.
//! The schemas follow the descriptors Spotify's desktop client carries.

use std::io::Write as _;

use anyhow::{Context as _, Result};
use flate2::{Compression, write::GzEncoder};
use prost::Message as _;
use reqwest::Method;
use reqwest::header::{self, HeaderMap, HeaderValue};

use crate::{Session, http};

const PUBLISH: &str = "/gabo-receiver-service/v3/events/";
const CONTENT: &str = "application/x-protobuf";

/// One event on its way to the sender. Fragments carry the event itself under `message` and
/// what Spotify knows about the sending app under the `context_*` names.
#[derive(prost::Message)]
pub struct EventEnvelope {
    #[prost(string, tag = "2")]
    pub event_name: String,
    #[prost(message, repeated, tag = "3")]
    pub event_fragment: Vec<EventFragment>,
    /// Names the sequence `sequence_number` counts in, the same for every event an install
    /// sends.
    #[prost(bytes = "vec", tag = "4")]
    pub sequence_id: Vec<u8>,
    #[prost(int64, tag = "5")]
    pub sequence_number: i64,
}

#[derive(prost::Message)]
pub struct EventFragment {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(bytes = "vec", tag = "2")]
    pub data: Vec<u8>,
}

impl EventFragment {
    pub fn new(name: &str, message: &impl prost::Message) -> Self {
        Self {
            name: name.to_owned(),
            data: message.encode_to_vec(),
        }
    }
}

#[derive(prost::Message)]
pub struct PublishEventsRequest {
    #[prost(message, repeated, tag = "1")]
    pub event: Vec<EventEnvelope>,
    #[prost(bool, tag = "2")]
    pub suppress_persist: bool,
}

/// The sender's answer. An empty one means every event was taken.
#[derive(prost::Message)]
pub struct PublishEventsResponse {
    #[prost(message, repeated, tag = "1")]
    pub error: Vec<EventError>,
}

#[derive(prost::Message)]
pub struct EventError {
    /// Which event of the request it is about, counted from 0.
    #[prost(int32, tag = "1")]
    pub index: i32,
    #[prost(bool, tag = "2")]
    pub transient: bool,
    #[prost(int32, tag = "3")]
    pub reason: i32,
}

/// The fragment that carries raw bytes under field 1, which is how the client and install ids
/// travel.
#[derive(prost::Message)]
pub struct Id {
    #[prost(bytes = "vec", tag = "1")]
    pub value: Vec<u8>,
}

/// `context_time`, in milliseconds since the epoch.
#[derive(prost::Message)]
pub struct Time {
    #[prost(int64, tag = "1")]
    pub value: i64,
}

/// `context_sdk`, the event sender's own version and what it is written in.
#[derive(prost::Message)]
pub struct Sdk {
    #[prost(string, tag = "1")]
    pub version_name: String,
    #[prost(string, tag = "2")]
    pub r#type: String,
}

/// `context_application_desktop`. The session id is new every time the app starts.
#[derive(prost::Message)]
pub struct ApplicationDesktop {
    #[prost(string, tag = "1")]
    pub version_string: String,
    #[prost(int64, tag = "2")]
    pub version_code: i64,
    #[prost(bytes = "vec", tag = "3")]
    pub session_id: Vec<u8>,
}

/// `context_device_desktop`.
#[derive(prost::Message)]
pub struct DeviceDesktop {
    #[prost(string, tag = "1")]
    pub platform_type: String,
    #[prost(string, tag = "2")]
    pub device_manufacturer: String,
    #[prost(string, tag = "3")]
    pub device_model: String,
    #[prost(string, tag = "4")]
    pub device_id: String,
    #[prost(string, tag = "5")]
    pub os_version: String,
}

/// One stretch of a track playing, from where it started to where playback left it. The tags
/// are Spotify's, and only the fields Sonora fills are listed.
#[derive(prost::Message)]
pub struct RawCoreStream {
    /// 16 random bytes, new for every stream.
    #[prost(bytes = "vec", tag = "1")]
    pub playback_id: Vec<u8>,
    #[prost(bytes = "vec", tag = "2")]
    pub parent_playback_id: Vec<u8>,
    // #[prost(string, tag = "3")]
    // pub video_session_id: String,
    /// The 20-byte id of the file that played.
    #[prost(bytes = "vec", tag = "4")]
    pub media_id: Vec<u8>,
    #[prost(string, tag = "5")]
    pub media_type: String,
    // #[prost(string, tag = "6")]
    // pub feature_identifier: String,
    // #[prost(string, tag = "7")]
    // pub feature_version: String,
    // #[prost(string, tag = "8")]
    // pub view_uri: String,
    #[prost(string, tag = "9")]
    pub source_start: String,
    /// `playbtn`, `trackdone` or `fwdbtn`.
    #[prost(string, tag = "10")]
    pub reason_start: String,
    #[prost(string, tag = "11")]
    pub source_end: String,
    /// `trackdone`, `fwdbtn` or `endplay`.
    #[prost(string, tag = "12")]
    pub reason_end: String,
    /// Milliseconds since the epoch.
    #[prost(int64, tag = "13")]
    pub playback_start_time: i64,
    #[prost(int32, tag = "14")]
    pub ms_played: i32,
    #[prost(int32, tag = "15")]
    pub ms_played_nominal: i32,
    // #[prost(int32, tag = "16")]
    // pub ms_played_overlapping: i32,
    // #[prost(int32, tag = "17")]
    // pub ms_played_video: i32,
    // #[prost(int32, tag = "18")]
    // pub ms_played_background: i32,
    // #[prost(int32, tag = "19")]
    // pub ms_played_fullscreen: i32,
    // #[prost(bool, tag = "20")]
    // pub live: bool,
    #[prost(bool, tag = "21")]
    pub shuffle: bool,
    #[prost(string, tag = "22")]
    pub audio_format: String,
    #[prost(string, tag = "23")]
    pub play_context: String,
    #[prost(string, tag = "24")]
    pub content_uri: String,
    // #[prost(string, tag = "25")]
    // pub displayed_content_uri: String,
    #[prost(bool, tag = "26")]
    pub content_is_downloaded: bool,
    #[prost(bool, tag = "27")]
    pub incognito_mode: bool,
    /// Where the track came from, `context` for a collection.
    #[prost(string, tag = "28")]
    pub provider: String,
    // #[prost(string, tag = "29")]
    // pub referrer: String,
    #[prost(string, tag = "32")]
    pub streaming_rule: String,
    #[prost(int64, tag = "37")]
    pub core_version: i64,
    #[prost(string, tag = "38")]
    pub core_bundle: String,
    #[prost(bool, tag = "39")]
    pub is_assumed_premium: bool,
    #[prost(string, tag = "44")]
    pub connect_controller_device_id_v2: String,
    #[prost(string, tag = "45")]
    pub playback_stack: String,
    #[prost(bytes = "vec", tag = "53")]
    pub stream_id: Vec<u8>,
    #[prost(int64, tag = "56")]
    pub end_timestamp: i64,
    #[prost(string, tag = "59")]
    pub player_session_id: String,
    #[prost(string, tag = "69")]
    pub playback_stacks: String,
    #[prost(string, tag = "71")]
    pub orchestration_stack: String,
    #[prost(string, tag = "78")]
    pub controlling_device_brand: String,
    #[prost(string, tag = "79")]
    pub controlling_device_model: String,
    #[prost(string, tag = "80")]
    pub controlling_device_type: String,
}

/// Sends a batch of events, gzipped as Spotify's players send them. Fails when the sender
/// refuses any of them.
pub async fn publish(session: &Session, events: Vec<EventEnvelope>) -> Result<()> {
    let request = PublishEventsRequest {
        event: events,
        suppress_persist: false,
    };
    let mut gzip = GzEncoder::new(Vec::new(), Compression::fast());
    gzip.write_all(&request.encode_to_vec())?;
    let body = gzip.finish()?;
    let headers = HeaderMap::from_iter([
        (header::CONTENT_TYPE, HeaderValue::from_static(CONTENT)),
        (header::CONTENT_ENCODING, HeaderValue::from_static("gzip")),
    ]);
    let answer = http::send(session, Method::POST, PUBLISH, headers, body.into())
        .await
        .context("cannot send events to Spotify")?;
    let refused = PublishEventsResponse::decode(answer).context("cannot read the event answer")?;
    if let Some(error) = refused.error.first() {
        anyhow::bail!(
            "Spotify refused event {} with reason {} (transient: {})",
            error.index,
            error.reason,
            error.transient
        );
    }
    Ok(())
}
