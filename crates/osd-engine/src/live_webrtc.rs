//! GPT-Live over WebRTC, so the voice model sees the screen as live video.
//!
//! Two connections share one session:
//! - **WebRTC** carries the media: the microphone as Opus, the screen as H.264 video, and the
//!   voice model's speech as Opus coming back.
//! - **A sideband WebSocket** attached to the same session carries every event and command,
//!   like the WebSocket engine in [`crate::gpt_live`]. A WebRTC data channel could carry them
//!   too, but its messages may be too small for the pictures that go with each result.
//!
//! The protocol logic is [`LiveSession`]'s, shared with the WebSocket engine; this module only
//! moves media and messages.

use crate::gpt_live::{self, LiveSession, TICK};
use crate::realtime::{RealtimeConfig, SessionEnd};
use crate::{EngineError, EngineEvent, EngineInput};
use futures_util::{SinkExt, StreamExt};
use rtc::interceptor::Registry;
use rtc::media::Sample;
use rtc::media_stream::MediaStreamTrack;
use rtc::peer_connection::configuration::RTCConfigurationBuilder;
use rtc::peer_connection::configuration::interceptor_registry::register_default_interceptors;
use rtc::peer_connection::configuration::media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine};
use rtc::peer_connection::sdp::RTCSessionDescription;
use rtc::rtp_transceiver::PayloadType;
use rtc::rtp_transceiver::rtp_sender::{
    RTCRtpCodec, RTCRtpCodecParameters, RTCRtpCodingParameters, RTCRtpEncodingParameters, RtpCodecKind,
};
use serde_json::{Value, json};
use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;
use webrtc::media_stream::Track;
use webrtc::media_stream::track_local::TrackLocal;
use webrtc::media_stream::track_local::static_sample::TrackLocalStaticSample;
use webrtc::media_stream::track_remote::{TrackRemote, TrackRemoteEvent};
use webrtc::peer_connection::{
    PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState,
    RTCPeerConnectionState,
};
use webrtc::rtp_transceiver::RtpSender;
use webrtc::runtime::{Runtime, Sender, channel, default_runtime};

/// Where a WebRTC session is created: the HTTP request carries the offer and starts it.
const SESSIONS_ENDPOINT: &str = "https://api.openai.com/v1/live/sessions";
/// Opus runs at 48 kHz; the app's audio at [`crate::SAMPLE_RATE`], half that.
const OPUS_RATE: u32 = 48_000;
/// One Opus frame: 20 ms at 48 kHz.
const OPUS_FRAME: usize = 960;
/// How long gathering this Mac's network addresses may take before the offer goes out with
/// what it has. Without a STUN server it takes a moment.
const GATHER_TIMEOUT: Duration = Duration::from_secs(3);
/// Video bitrate: enough for sharp text in screen content at up to six frames a second.
const VIDEO_BITRATE: u32 = 2_500_000;
/// A full picture (a key frame) at least this often, so the service can always decode.
const KEY_FRAME_INTERVAL: Duration = Duration::from_secs(2);

fn connection(error: impl std::fmt::Display) -> EngineError {
    EngineError::Connection(error.to_string())
}

/// Reacts to the peer connection: gathering done, connection lost, the voice's audio track.
struct Handler {
    runtime: Arc<dyn Runtime>,
    gathered: Sender<()>,
    lost: UnboundedSender<String>,
    speech: UnboundedSender<Vec<i16>>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for Handler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            let _ = self.gathered.try_send(());
        }
    }

    async fn on_connection_state_change(&self, state: RTCPeerConnectionState) {
        if matches!(state, RTCPeerConnectionState::Failed | RTCPeerConnectionState::Disconnected) {
            let _ = self.lost.send(format!("the media connection is {state}"));
        }
    }

    async fn on_track(&self, track: Arc<dyn TrackRemote>) {
        if track.kind().await != RtpCodecKind::Audio {
            return;
        }
        let speech = self.speech.clone();
        self.runtime.spawn(Box::pin(async move {
            let Ok(mut decoder) = opus::Decoder::new(OPUS_RATE, opus::Channels::Mono) else { return };
            // The longest Opus frame is 120 ms.
            let mut pcm = vec![0_i16; 5_760];
            while let Some(event) = track.poll().await {
                let TrackRemoteEvent::OnRtpPacket(packet) = event else { continue };
                let Ok(count) = decoder.decode(&packet.payload, &mut pcm, false) else { continue };
                if speech.send(halve_rate(&pcm[..count])).is_err() {
                    break;
                }
            }
        }));
    }
}

/// 48 kHz to 24 kHz: the mean of each pair of samples.
fn halve_rate(samples: &[i16]) -> Vec<i16> {
    samples
        .chunks(2)
        .map(|pair| (pair.iter().map(|&s| i32::from(s)).sum::<i32>() / pair.len() as i32) as i16)
        .collect()
}

/// 24 kHz to 48 kHz: each sample, preceded by the midpoint from the one before.
fn double_rate(samples: &[i16], previous: &mut i16) -> Vec<i16> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        out.push(((i32::from(*previous) + i32::from(sample)) / 2) as i16);
        out.push(sample);
        *previous = sample;
    }
    out
}

/// A random SSRC, the identifier of an outgoing media stream.
fn random_ssrc() -> u32 {
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(Instant::now().elapsed().as_nanos());
    hasher.finish() as u32
}

fn opus_codec() -> RTCRtpCodecParameters {
    RTCRtpCodecParameters {
        rtp_codec: RTCRtpCodec {
            mime_type: MIME_TYPE_OPUS.to_owned(),
            clock_rate: OPUS_RATE,
            channels: 2,
            sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
            rtcp_feedback: vec![],
        },
        payload_type: 111,
    }
}

fn h264_codec() -> RTCRtpCodecParameters {
    RTCRtpCodecParameters {
        rtp_codec: RTCRtpCodec {
            mime_type: MIME_TYPE_H264.to_owned(),
            clock_rate: 90_000,
            channels: 0,
            // Constrained baseline, which OpenH264 writes, up to level 3.1.
            sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
                .to_owned(),
            rtcp_feedback: vec![],
        },
        payload_type: 102,
    }
}

fn local_track(
    kind: RtpCodecKind,
    codec: &RTCRtpCodecParameters,
) -> Result<Arc<TrackLocalStaticSample>, EngineError> {
    let track = TrackLocalStaticSample::new(
        Instant::now(),
        MediaStreamTrack::new(
            format!("openskydrive-{kind}"),
            format!("openskydrive-{kind}-track"),
            format!("openskydrive-{kind}"),
            kind,
            vec![RTCRtpEncodingParameters {
                rtp_coding_parameters: RTCRtpCodingParameters {
                    ssrc: Some(random_ssrc()),
                    ..Default::default()
                },
                codec: codec.rtp_codec.clone(),
                ..Default::default()
            }],
        ),
    )
    .map_err(connection)?;
    Ok(Arc::new(track))
}

/// The payload type and SSRC an outgoing track writes with, once negotiated.
async fn stream_of(
    sender: &Arc<dyn RtpSender>,
    track: &TrackLocalStaticSample,
) -> Result<(PayloadType, u32), EngineError> {
    let payload = sender
        .get_parameters()
        .await
        .map_err(connection)?
        .rtp_parameters
        .codecs
        .first()
        .map(|codec| codec.payload_type)
        .ok_or_else(|| connection("the service accepted no codec for a track"))?;
    let ssrc = *track.ssrcs().await.first().ok_or_else(|| connection("a track has no stream"))?;
    Ok((payload, ssrc))
}

/// The microphone as Opus at 48 kHz, 20 ms a frame.
struct Microphone {
    encoder: opus::Encoder,
    pending: Vec<i16>,
    previous: i16,
}

impl Microphone {
    fn new() -> Result<Self, EngineError> {
        let encoder = opus::Encoder::new(OPUS_RATE, opus::Channels::Mono, opus::Application::Voip)
            .map_err(connection)?;
        Ok(Self { encoder, pending: Vec::new(), previous: 0 })
    }

    /// Takes 24 kHz samples; returns the Opus frames that are complete.
    fn frames(&mut self, samples: &[i16]) -> Vec<Vec<u8>> {
        self.pending.extend(double_rate(samples, &mut self.previous));
        let mut frames = Vec::new();
        while self.pending.len() >= OPUS_FRAME {
            let frame: Vec<i16> = self.pending.drain(..OPUS_FRAME).collect();
            if let Ok(packet) = self.encoder.encode_vec(&frame, 4_000) {
                frames.push(packet);
            }
        }
        frames
    }
}

/// The screen as H.264.
struct Screen {
    encoder: openh264::encoder::Encoder,
    last_frame: Option<Instant>,
    last_key_frame: Option<Instant>,
}

impl Screen {
    fn new() -> Result<Self, EngineError> {
        use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, UsageType};
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .bitrate(BitRate::from_bps(VIDEO_BITRATE))
            .max_frame_rate(FrameRate::from_hz(6.0))
            .skip_frames(false);
        let encoder =
            Encoder::with_api_config(openh264::OpenH264API::from_source(), config).map_err(connection)?;
        Ok(Self { encoder, last_frame: None, last_key_frame: None })
    }

    /// Encodes one picture; `None` when it cannot be, such as with an odd size.
    fn encode(&mut self, rgbx: &[u8], width: u32, height: u32, now: Instant) -> Option<(Vec<u8>, Duration)> {
        use openh264::formats::{RgbaSliceU8, YUVBuffer};
        let (width, height) = (width as usize, height as usize);
        if width % 2 != 0 || height % 2 != 0 || rgbx.len() != width * height * 4 {
            return None;
        }
        if self.last_key_frame.is_none_or(|last| now.saturating_duration_since(last) >= KEY_FRAME_INTERVAL) {
            self.encoder.force_intra_frame();
            self.last_key_frame = Some(now);
        }
        let yuv = YUVBuffer::from_rgb_source(RgbaSliceU8::new(rgbx, (width, height)));
        let data = self.encoder.encode(&yuv).ok()?.to_vec();
        let duration = self.last_frame.map_or(Duration::from_millis(500), |last| {
            now.saturating_duration_since(last).clamp(Duration::from_millis(50), Duration::from_secs(2))
        });
        self.last_frame = Some(now);
        Some((data, duration))
    }
}

/// Creates the session: sends the offer with the settings, returns the session's id and the
/// service's answer.
async fn create_session(
    config: &RealtimeConfig,
    backend_model: &str,
    backend_effort: &str,
    offer: String,
) -> Result<(String, String), EngineError> {
    let body = json!({
        "session": gpt_live::session_config_with(
            &config.model,
            &config.settings,
            backend_model,
            backend_effort,
            true,
            &config.speech_eagerness,
            config.standby_seconds,
        ),
        "transport": { "type": "webrtc", "sdp": offer },
    });
    let bearer = format!("Bearer {}", config.api_key.expose());
    let answer = tokio::task::spawn_blocking(move || -> Result<Value, EngineError> {
        let mut response = ureq::post(SESSIONS_ENDPOINT)
            .header("Authorization", &bearer)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .send_json(body)
            // A transport error's text can include request details.
            .map_err(|_| connection("the service could not be reached"))?;
        let status = response.status().as_u16();
        let value: Value = response.body_mut().read_json().unwrap_or_default();
        if !(200..300).contains(&status) {
            let message =
                value.pointer("/error/message").and_then(Value::as_str).unwrap_or("no reason given");
            return Err(connection(format!("the service refused the session ({status}): {message}")));
        }
        Ok(value)
    })
    .await
    .map_err(connection)??;
    let id = answer.pointer("/session/id").and_then(Value::as_str);
    let sdp = answer.pointer("/transport/sdp").and_then(Value::as_str);
    match (id, sdp) {
        (Some(id), Some(sdp)) => Ok((id.to_owned(), sdp.to_owned())),
        _ => Err(connection("the service's answer has no session or no media description")),
    }
}

/// Runs one session over WebRTC and says why it ended, like [`gpt_live::run_session`].
///
/// # Errors
/// Returns an error when the session cannot be created or connected, or a connection breaks.
pub async fn run_session(
    config: RealtimeConfig,
    inputs: &mut UnboundedReceiver<EngineInput>,
    on_event: &mut (dyn FnMut(EngineEvent) -> bool + Send),
) -> Result<SessionEnd, EngineError> {
    const SETUP_TIMEOUT: Duration = Duration::from_secs(15);
    const SEND_TIMEOUT: Duration = Duration::from_secs(15);
    const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
    const RENEWAL_GRACE: Duration = Duration::from_secs(4 * 60);

    let (backend_model, backend_effort) = gpt_live::backend_of(&config);

    // The peer connection, with one Opus and one H.264 track going out.
    let mut media_engine = MediaEngine::default();
    let (audio_codec, video_codec) = (opus_codec(), h264_codec());
    media_engine.register_codec(audio_codec.clone(), RtpCodecKind::Audio).map_err(connection)?;
    media_engine.register_codec(video_codec.clone(), RtpCodecKind::Video).map_err(connection)?;
    let registry = register_default_interceptors(Registry::new(), &mut media_engine).map_err(connection)?;
    let runtime = default_runtime().ok_or_else(|| connection("no async runtime for WebRTC"))?;
    let (gathered, mut gathered_rx) = channel::<()>(1);
    let (lost, mut lost_rx) = unbounded_channel();
    let (speech, mut speech_rx) = unbounded_channel();
    let handler = Arc::new(Handler { runtime: Arc::clone(&runtime), gathered, lost, speech });
    let peer = PeerConnectionBuilder::new()
        // No STUN server: the service has a public address, and asking a STUN server only
        // delays the offer by seconds.
        .with_configuration(RTCConfigurationBuilder::new().build())
        .with_media_engine(media_engine)
        .with_interceptor_registry(registry)
        .with_handler(handler)
        .with_runtime(runtime)
        .with_udp_addrs(vec!["0.0.0.0:0"])
        .build()
        .await
        .map_err(connection)?;
    let audio = local_track(RtpCodecKind::Audio, &audio_codec)?;
    let audio_sender = peer.add_track(Arc::clone(&audio) as Arc<dyn TrackLocal>).await.map_err(connection)?;
    let video = local_track(RtpCodecKind::Video, &video_codec)?;
    let video_sender = peer.add_track(Arc::clone(&video) as Arc<dyn TrackLocal>).await.map_err(connection)?;

    let offer = peer.create_offer(None).await.map_err(connection)?;
    peer.set_local_description(offer).await.map_err(connection)?;
    let _ = tokio::time::timeout(GATHER_TIMEOUT, gathered_rx.recv()).await;
    let offer = peer.local_description().await.ok_or_else(|| connection("no local media description"))?.sdp;

    let (session_id, answer) = create_session(&config, &backend_model, &backend_effort, offer).await?;
    peer.set_remote_description(RTCSessionDescription::answer(answer).map_err(connection)?)
        .await
        .map_err(connection)?;
    let (audio_payload, audio_ssrc) = stream_of(&audio_sender, &audio).await?;
    let (video_payload, video_ssrc) = stream_of(&video_sender, &video).await?;

    // The sideband, for every event and command.
    let mut request = format!("wss://api.openai.com/v1/live/sessions/{session_id}/attach")
        .into_client_request()
        .map_err(connection)?;
    let mut bearer = HeaderValue::from_str(&format!("Bearer {}", config.api_key.expose()))
        .map_err(|_| EngineError::InvalidKey)?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, bearer);
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (socket, _) = tokio::time::timeout(SETUP_TIMEOUT, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| connection("the service did not answer in time"))?
        .map_err(connection)?;
    let (mut writer, mut reader) = socket.split();
    let send = |message: Value| Message::Text(message.to_string().into());

    let mut session = LiveSession::with_transport(config.settings.clone(), &backend_model, true);
    let mut microphone = Microphone::new()?;
    let mut screen = Screen::new()?;
    let max_session = config.max_session;
    let time_limit = async {
        match max_session {
            Some(limit) => tokio::time::sleep(limit).await,
            None => std::future::pending().await,
        }
    };
    let hard_limit = async {
        match max_session {
            Some(limit) => tokio::time::sleep(limit.saturating_add(RENEWAL_GRACE)).await,
            None => std::future::pending().await,
        }
    };
    let ready_deadline = tokio::time::sleep(SETUP_TIMEOUT);
    tokio::pin!(time_limit, hard_limit, ready_deadline);
    let mut ticks = tokio::time::interval(TICK);
    let (mut is_ready, mut is_renewal_due, mut is_renewal_requested) = (false, false, false);

    let result: Result<SessionEnd, EngineError> = loop {
        let mut events = Vec::new();
        let mut outgoing = Vec::new();
        tokio::select! {
            () = &mut time_limit, if !is_renewal_due => is_renewal_due = true,
            () = &mut hard_limit => break Ok(SessionEnd::TimeLimit),
            () = &mut ready_deadline, if !is_ready => {
                break Err(connection("the service did not start the session in time"));
            }
            _ = ticks.tick() => events = session.tick(Instant::now()),
            Some(reason) = lost_rx.recv() => break Err(connection(reason)),
            Some(samples) = speech_rx.recv() => events = session.output_audio(samples, Instant::now()),
            input = inputs.recv() => match input {
                Some(EngineInput::Renew) => {
                    is_renewal_due = true;
                    is_renewal_requested = true;
                }
                Some(EngineInput::Suspend) => break Ok(SessionEnd::Paused),
                Some(EngineInput::Audio(samples)) => {
                    for frame in microphone.frames(&samples) {
                        let sample = Sample { data: frame.into(), duration: Duration::from_millis(20), ..Sample::new(Instant::now()) };
                        // A frame that cannot be written is lost like a network drop.
                        let _ = audio.sample_writer(audio_ssrc, audio_payload).write_sample(&sample).await;
                    }
                }
                Some(EngineInput::VideoFrame { rgbx, width, height }) => {
                    let now = Instant::now();
                    if let Some((data, duration)) = screen.encode(&rgbx, width, height, now) {
                        let sample = Sample { data: data.into(), duration, ..Sample::new(now) };
                        let _ = video.sample_writer(video_ssrc, video_payload).write_sample(&sample).await;
                    }
                }
                Some(input) => outgoing = session.outgoing(input),
                None => break Ok(SessionEnd::InputsClosed),
            },
            message = reader.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    gpt_live::trace("<-", text.as_str());
                    let (more, new_events) = session.incoming(text.as_str(), Instant::now());
                    if text.as_str().contains("\"session.closed\"") {
                        for event in new_events {
                            let _ = on_event(event);
                        }
                        break Ok(SessionEnd::ServerClosed);
                    }
                    outgoing = more;
                    events = new_events;
                }
                Some(Ok(Message::Close(_))) | None => break Ok(SessionEnd::ServerClosed),
                Some(Ok(_)) => {}
                Some(Err(error)) => break Err(connection(error)),
            },
        }
        let mut is_listening = true;
        for event in events {
            is_ready |= matches!(event, EngineEvent::Ready);
            if !on_event(event) {
                is_listening = false;
            }
        }
        if !is_listening {
            break Ok(SessionEnd::InputsClosed);
        }
        let mut failure = None;
        for message in outgoing {
            gpt_live::trace("->", message.get("type").and_then(Value::as_str).unwrap_or_default());
            match tokio::time::timeout(SEND_TIMEOUT, writer.send(send(message))).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => failure = Some(connection(error)),
                Err(_) => failure = Some(connection("the service did not accept a message in time")),
            }
        }
        if let Some(error) = failure {
            break Err(error);
        }
        if is_renewal_due && !session.is_busy(Instant::now()) {
            break Ok(if is_renewal_requested { SessionEnd::Renewed } else { SessionEnd::TimeLimit });
        }
    };

    // `session.close` ends billing at once; `session.closed` confirms it with the final usage.
    if !matches!(result, Ok(SessionEnd::ServerClosed)) {
        gpt_live::trace("->", "session.close");
        let _ =
            tokio::time::timeout(CLOSE_TIMEOUT, writer.send(send(json!({ "type": "session.close" })))).await;
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
            while let Some(Ok(message)) = reader.next().await {
                let Message::Text(text) = message else { continue };
                if !text.as_str().contains("\"session.closed\"") {
                    continue;
                }
                gpt_live::trace("<-", text.as_str());
                let (_, closing) = session.incoming(text.as_str(), Instant::now());
                for event in closing {
                    let _ = on_event(event);
                }
                break;
            }
        })
        .await;
    }
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, writer.close()).await;
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, peer.close()).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_is_doubled_and_halved_back() {
        let mut previous = 0;
        let doubled = double_rate(&[100, 200, -300], &mut previous);
        assert_eq!(doubled, vec![50, 100, 150, 200, -50, -300]);
        assert_eq!(previous, -300);
        assert_eq!(halve_rate(&doubled), vec![75, 175, -175]);
        assert_eq!(halve_rate(&[7]), vec![7]);
    }

    #[test]
    fn the_microphone_makes_twenty_millisecond_frames() {
        let mut microphone = Microphone::new().expect("encoder");
        // 10 ms at 24 kHz is half a frame at 48 kHz.
        assert!(microphone.frames(&[0; 240]).is_empty());
        assert_eq!(microphone.frames(&[0; 240]).len(), 1);
        assert_eq!(microphone.frames(&[0; 1440]).len(), 3);
    }

    #[test]
    fn the_screen_encodes_even_sizes_and_starts_with_a_key_frame() {
        let mut screen = Screen::new().expect("encoder");
        let now = Instant::now();
        assert!(screen.encode(&[0; 3 * 2 * 4], 3, 2, now).is_none(), "odd width");
        let (data, duration) = screen.encode(&vec![128; 64 * 32 * 4], 64, 32, now).expect("encoded");
        // An Annex B stream that starts with a start code.
        assert!(data.starts_with(&[0, 0, 0, 1]) || data.starts_with(&[0, 0, 1]));
        assert_eq!(duration, Duration::from_millis(500));
        let (_, duration) = screen
            .encode(&vec![128; 64 * 32 * 4], 64, 32, now + Duration::from_millis(300))
            .expect("encoded");
        assert_eq!(duration, Duration::from_millis(300));
    }

    #[test]
    fn a_webrtc_session_leaves_the_audio_format_out_and_sees_the_screen() {
        let settings = crate::protocol::SessionSettings {
            instructions: "COMMANDS".to_owned(),
            voice: "alloy".to_owned(),
            language: crate::Language::Italian,
        };
        let session = gpt_live::session_config("gpt-live-1.2", &settings, "gpt-6.3-astra", "low", true);
        assert!(session["audio"].get("format").is_none());
        assert_eq!(session["audio"]["output"]["voice"], "alloy");
        assert!(session["instructions"].as_str().is_some_and(|text| text.contains("live video")));
        let over_socket = gpt_live::session_config("gpt-live-1.2", &settings, "gpt-6.3-astra", "low", false);
        assert_eq!(over_socket["audio"]["format"]["rate"], 24_000);
        assert!(over_socket["instructions"].as_str().is_some_and(|text| !text.contains("live video")));
    }
}
