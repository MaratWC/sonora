//! Reports what Sonora's engine streamed, the way Spotify's own players do, so a play counts for
//! the account and shows up among its recently played. Soloist reports its own streams.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use music::connect::Collection;
use music::{Cause, Stream};
use sha1::{Digest as _, Sha1};
use spotifyapis::id::track_uri;
use spotifyapis::proto::event_sender::{
    self, ApplicationDesktop, DeviceDesktop, EventEnvelope, EventFragment, Id, RawCoreStream, Sdk,
    Time,
};

use crate::connect::collection_uri;
use crate::session::Session;

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What Sonora calls itself wherever Spotify asks which app or device is playing.
const BRAND: &str = "sonora";
/// The core build and player stack Spotify's desktop client 1.2.95 reports. The sender takes a
/// stream without a plausible core version or a known stack and then never counts it, so Sonora
/// names these.
const CORE_VERSION: i64 = 6_005_200_000_001_894;
const PLAYBACK_STACK: &str = "boombox";

/// This run's identity for the event sender. Each run counts its events from 1 under a sequence
/// id of its own, so a restart never repeats a number Spotify already has.
struct Run {
    sequence: Vec<u8>,
    session: Vec<u8>,
    next: AtomicI64,
}

static RUN: LazyLock<Run> = LazyLock::new(|| Run {
    sequence: random(20),
    session: random(16),
    next: AtomicI64::new(1),
});

/// Sends one finished stream as a `RawCoreStream`. A stream that played nothing is dropped, as
/// Spotify's players drop it.
pub(crate) async fn report(session: &Session, stream: Stream) -> Result<()> {
    if stream.played < Duration::from_millis(1) {
        return Ok(());
    }
    let context = stream
        .context
        .as_ref()
        .map(|context| collection_uri(context, session.username()))
        .unwrap_or_default();
    let source = source(stream.context.as_ref());
    let played = i32::try_from(stream.played.as_millis()).unwrap_or(i32::MAX);
    let event = RawCoreStream {
        playback_id: random(16),
        parent_playback_id: vec![0; 16],
        media_type: "audio".to_owned(),
        source_start: source.to_owned(),
        reason_start: reason(stream.began, true).to_owned(),
        source_end: source.to_owned(),
        reason_end: reason(stream.stopped, false).to_owned(),
        playback_start_time: millis(stream.started),
        ms_played: played,
        ms_played_nominal: played,
        shuffle: stream.shuffle,
        play_context: context,
        content_uri: track_uri(&stream.track_id),
        provider: match stream.context {
            Some(_) => "context".to_owned(),
            None => String::new(),
        },
        streaming_rule: "none".to_owned(),
        core_version: CORE_VERSION,
        is_assumed_premium: true,
        stream_id: random(16),
        end_timestamp: millis(stream.ended),
        controlling_device_brand: BRAND.to_owned(),
        controlling_device_model: "Sonora".to_owned(),
        controlling_device_type: "computer".to_owned(),
        playback_stack: PLAYBACK_STACK.to_owned(),
        ..Default::default()
    };
    let uri = event.content_uri.clone();
    event_sender::publish(
        session.api(),
        vec![envelope(
            session,
            "RawCoreStream",
            EventFragment::new("message", &event),
        )],
    )
    .await?;
    log::debug!(
        "spotify: reported {played} ms of {uri} ({} to {})",
        event.reason_start,
        event.reason_end
    );
    Ok(())
}

/// Wraps an event's `message` fragment with the fragments that say which app and device sent it.
fn envelope(session: &Session, name: &str, message: EventFragment) -> EventEnvelope {
    let client = hex(session.api().client_id());
    EventEnvelope {
        event_name: name.to_owned(),
        event_fragment: vec![
            message,
            EventFragment::new("context_client_id", &Id { value: client }),
            EventFragment::new(
                "context_installation_id",
                &Id {
                    value: installation(session.device_id()),
                },
            ),
            EventFragment::new(
                "context_application_desktop",
                &ApplicationDesktop {
                    version_string: format!("Sonora {VERSION}"),
                    version_code: 0,
                    session_id: RUN.session.clone(),
                },
            ),
            EventFragment::new(
                "context_device_desktop",
                &DeviceDesktop {
                    platform_type: std::env::consts::OS.to_owned(),
                    device_id: session.device_id().to_owned(),
                    ..Default::default()
                },
            ),
            EventFragment::new(
                "context_time",
                &Time {
                    value: millis(SystemTime::now()),
                },
            ),
            EventFragment::new(
                "context_sdk",
                &Sdk {
                    version_name: format!("{BRAND} {VERSION}"),
                    r#type: "rust".to_owned(),
                },
            ),
        ],
        sequence_id: RUN.sequence.clone(),
        sequence_number: RUN.next.fetch_add(1, Ordering::Relaxed),
    }
}

/// How Spotify names the way a stream began or ended.
fn reason(cause: Cause, start: bool) -> &'static str {
    match (cause, start) {
        (Cause::Finished, _) => "trackdone",
        (Cause::Skipped, _) => "fwdbtn",
        (Cause::Listener, true) => "playbtn",
        (Cause::Listener, false) => "endplay",
    }
}

/// The kind of page a stream was started from, as Spotify's players name it.
fn source(context: Option<&Collection>) -> &'static str {
    match context {
        Some(Collection::Album(_)) => "album",
        Some(Collection::Playlist(_)) => "playlist",
        Some(Collection::Saved) => "collection",
        Some(Collection::Radio(_) | Collection::CollectionRadio(..)) => "radio",
        None => "unknown",
    }
}

/// A stable 16-byte install id worked out from the device id, so it stays the same across runs
/// without a file of its own.
fn installation(device_id: &str) -> Vec<u8> {
    Sha1::digest(format!("sonora-installation:{device_id}").as_bytes())[..16].to_vec()
}

/// The raw bytes of a hex string such as the client id. Anything that is not hex is skipped.
fn hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

fn millis(time: SystemTime) -> i64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

fn random(len: usize) -> Vec<u8> {
    std::iter::repeat_with(|| fastrand::u8(..))
        .take(len)
        .collect()
}
