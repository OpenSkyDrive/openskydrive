//! The WebSocket connection to OpenAI's GPT-Live API (`gpt-live-1.2`).
//!
//! GPT-Live holds the spoken conversation by itself: it listens while it speaks and decides
//! when to answer. It cannot see the screen. Work on the computer is delegated to a
//! Responses model (by default `gpt-6.3-astra`), which calls the same `act` tool as the realtime
//! engine. Its results come back with a picture of the screen in the function output.
//!
//! The app around the engine thinks in replies that start and end and in finished sentences
//! of the person. GPT-Live sends neither: transcripts are continuous fragments with no turns.
//! [`LiveSession`] rebuilds both from quiet moments, so the app's log, cursor and cost work as
//! with the realtime engine. [`LiveSession`] holds the protocol logic with no I/O, so it is
//! tested directly; [`run_session`] connects it to the service.

use crate::cost::{self, Usage};
use crate::instructions::TOOL_NAME;
use crate::language::Language;
use crate::protocol::SessionSettings;
use crate::realtime::{ApiKey, RealtimeConfig, SessionEnd};
use crate::{EngineError, EngineEvent, EngineInput, SAMPLE_RATE};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::http::header::AUTHORIZATION;

/// The service endpoint. The model goes in the first message, not in the address.
const ENDPOINT: &str = "wss://api.openai.com/v1/live/sessions";

/// The Responses model that does the work on the screen, unless another is chosen.
pub const DEFAULT_BACKEND_MODEL: &str = "gpt-6.3-astra";

/// The backend's reasoning effort, unless another is chosen: measured with the locator,
/// "low" keeps clicks exact without being slow.
pub const DEFAULT_BACKEND_EFFORT: &str = "low";

/// The backend models offered in the menu, with their names there: the default first.
pub const BACKEND_MODELS: [(&str, &str); 2] =
    [("gpt-6.3-astra", "GPT-6.3 Astra"), ("gpt-6-luna", "GPT-6 Luna")];

/// The reasoning efforts offered in the menu, from the quickest to the most thorough. Both
/// backend models accept all of them in the Responses API.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// Splits a backend choice, `MODEL` or `MODEL:EFFORT`, into the model and the reasoning
/// effort, [`DEFAULT_BACKEND_EFFORT`] when none is given.
pub fn split_backend(choice: &str) -> (&str, &str) {
    match choice.trim().split_once(':') {
        Some((model, effort)) if !effort.trim().is_empty() => (model.trim(), effort.trim()),
        Some((model, _)) => (model.trim(), DEFAULT_BACKEND_EFFORT),
        None => (choice.trim(), DEFAULT_BACKEND_EFFORT),
    }
}

/// How long the person must be quiet before what they said counts as one finished sentence.
const SENTENCE_GAP: Duration = Duration::from_millis(900);
/// How long after its last sound the model counts as having stopped speaking.
const SPEECH_GAP: Duration = Duration::from_millis(1200);
/// How often the session looks for the end of a sentence or of speech.
pub const TICK: Duration = Duration::from_millis(200);
/// The loudest sample of an output chunk that still counts as silence. The service sends
/// audio all the time, silence included, since it listens and speaks at once.
const SILENCE_PEAK: i16 = 32;
/// How many event ids are remembered to drop replayed events.
const SEEN_EVENTS: usize = 512;
/// The most text one `session.thinking.append` may carry: the service allows 500 tokens.
const MAX_APPEND_CHARS: usize = 1500;

/// True for a GPT-Live model, which this engine serves instead of the realtime one.
pub fn is_live_model(model: &str) -> bool {
    model.starts_with("gpt-live-")
}

/// What the voice model is told: who it is, what it sees, and when to delegate. With
/// `sees_screen` it gets the screen as live video; without, it sees nothing and delegates
/// everything about the screen.
pub fn voice_instructions(language: Language, sees_screen: bool) -> String {
    let screen = if sees_screen {
        "- You see the user's main display as live video. Answer questions about what is on it yourself, at once: what is open, what a video shows, what changes. When the user asks you to watch or follow something, such as a video, watch it yourself and say what happens in short sentences as it happens.
- The video is sampled and small text can be wrong in it. To read small text exactly, and for everything that needs the mouse or keyboard (doing something in an app or on the web, typing, clicking, opening, pointing at something), delegate at once, without asking first: the backend gets sharp pictures."
    } else {
        "- You cannot see the screen or use the computer yourself. Delegate at once, without asking first, every request that involves the computer: doing something in an app or on the web, typing, clicking, opening, finding, reading or describing what is on the screen, watching or following something on it such as a video, pointing at something. Never guess what is on the screen.
- While the backend watches something for the user, it sends short updates for you to say: say each one briefly as it comes. If the user speaks, the watching stops; listen to them."
    };
    format!(
        "You are OpenSkyDrive, a voice assistant that shares the user's Mac. You talk with the user; a backend agent works on their computer for you.

# How to behave
- Be brief: one short sentence, about a dozen words at most, unless the user asks for more. No greeting, no filler, no repeating the request back, no offers of further help.
{screen}
- While the backend works, say nothing, or at most two or three words. When its result arrives, tell the user the outcome in a few words. Never invent a result the backend did not report.
- If what you hear is only noise, an unclear sound, or talk that is not meant for you, say nothing.
- If a request is ambiguous or risky (deleting, sending, buying, changing settings), ask before delegating it.
- Never say passwords or other secrets aloud.

# Language
{}",
        // The part about the command language is for the backend, which uses it.
        language.instruction().split(" The command language").next().unwrap_or_default()
    )
}

/// What the backend model is told: the command language of the realtime engine, plus how it
/// works behind the voice model.
pub fn backend_instructions(settings: &SessionSettings) -> String {
    format!(
        "{}

# Working behind a voice model
- A separate voice model talks with the user and hands you their requests about the computer. Your final text goes to it to be said aloud, so make it one short plain sentence with the outcome, without markdown, coordinates or command names.
- You see the screen only in the pictures that come with the results of `{TOOL_NAME}`. If you have no recent picture, first call `{TOOL_NAME}` with empty `commands`: it only returns a picture.
- Do the work yourself with `{TOOL_NAME}`, step by step, until the request is done or you must ask the user something; then say so in your final text.
- `say TEXT` is a line of `{TOOL_NAME}` that has the voice model say a short update aloud at once, while you go on working: `say Ora entra in scena un'auto rossa.` Use it only while watching.
- When the user asks you to watch, follow or describe something that moves, such as a video, give updates while you watch. Watch in steps: the first call is `watch 6`; every later call starts with `say` and one short sentence about what changed in the pictures you just got (nothing about earlier steps), then `watch 6`. Go on for as long as the user asked, or about a minute if they did not say, then give a short summary as your final text. If watching stopped early because the user spoke, stop and give your final text at once.",
        settings.full_instructions()
    )
}

/// The `act` tool, declared for the backend model.
fn act_tool() -> Value {
    json!({
        "type": "function",
        "name": TOOL_NAME,
        "description": "Use the mouse and keyboard and draw on the user's screen. One command per line; lines run in order. Returns what happened and a picture of the screen afterwards. Empty commands only return a picture.",
        "parameters": {
            "type": "object",
            "properties": {
                "commands": { "type": "string", "description": "Command lines separated by newlines; empty to only look." },
            },
            "required": ["commands"],
            "additionalProperties": false,
        },
        "strict": true,
    })
}

/// The first message over a WebSocket: the voice model, the voice, and the backend with its
/// one tool.
pub fn session_start(
    model: &str,
    settings: &SessionSettings,
    backend_model: &str,
    backend_effort: &str,
) -> Value {
    json!({
        "type": "session.start",
        "session": session_config(model, settings, backend_model, backend_effort, false),
    })
}

/// The session's settings. With `over_webrtc`, audio travels on negotiated media tracks, so
/// its format is left out, and the voice model sees the screen as video.
pub fn session_config(
    model: &str,
    settings: &SessionSettings,
    backend_model: &str,
    backend_effort: &str,
    over_webrtc: bool,
) -> Value {
    session_config_with(model, settings, backend_model, backend_effort, over_webrtc, "medium", None)
}

/// [`session_config`] with how readily the voice model speaks (`speech_eagerness`: `low`,
/// `medium` or `high`) and, over WebRTC, a standby after `standby_seconds` without words.
pub fn session_config_with(
    model: &str,
    settings: &SessionSettings,
    backend_model: &str,
    backend_effort: &str,
    over_webrtc: bool,
    speech_eagerness: &str,
    standby_seconds: Option<u32>,
) -> Value {
    let audio = if over_webrtc {
        json!({ "output": { "voice": settings.voice } })
    } else {
        json!({ "format": { "type": "audio/pcm", "rate": SAMPLE_RATE }, "output": { "voice": settings.voice } })
    };
    json!({
            "model": model,
            "instructions": voice_instructions(settings.language, over_webrtc),
            "audio": audio,
            "speech_eagerness": if speech_eagerness.is_empty() { "medium" } else { speech_eagerness },
            "delegation": {
                "type": "responses",
                // Waiting the longest allowed before an automatic acknowledgement keeps the
                // voice from announcing quick work that is done before it would speak.
                "acknowledgement_delay_ms": 800,
                "responses": {
                    "model": backend_model,
                    "instructions": backend_instructions(settings),
                    "tools": [act_tool()],
                    "tool_choice": "auto",
                    "parallel_tool_calls": false,
                    "reasoning": { "effort": backend_effort },
                },
            },
    })
    .as_object()
    .cloned()
    .map(|mut session| {
        // Standby exists only for sessions created over WebRTC.
        if let (true, Some(seconds)) = (over_webrtc, standby_seconds) {
            session.insert("wake_policy".to_owned(), json!({ "type": "speech" }));
            session.insert("idle_timeout_s".to_owned(), json!(seconds.clamp(5, 60)));
        }
        Value::Object(session)
    })
    .unwrap_or_default()
}

/// Text the voice model takes into account without being asked to speak; `null` delegation
/// makes it apply to the whole session.
fn thinking(content: &str) -> Value {
    json!({ "type": "session.thinking.append", "delegation_id": null, "content": clip(content) })
}

/// An instruction for the voice model from now on. It can cut off speech in progress.
fn instruction(content: &str) -> Value {
    json!({ "type": "session.instructions.append", "delegation_id": null, "content": clip(content) })
}

/// The last part of `text` that fits in one append, cut at a character boundary.
fn clip(text: &str) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(MAX_APPEND_CHARS)).collect()
}

fn image(jpeg: &[u8]) -> Value {
    json!({ "type": "input_image", "image_url": format!("data:image/jpeg;base64,{}", STANDARD.encode(jpeg)), "detail": "high" })
}

/// The result of one `act` call for the backend: the report, the pictures of a watch, then
/// the screen now and an enlarged area.
pub fn call_output(
    call_id: &str,
    report: &str,
    frames: &[Vec<u8>],
    picture: Option<&[u8]>,
    zoom: Option<&[u8]>,
) -> Value {
    let mut output = vec![json!({ "type": "input_text", "text": report })];
    for (index, jpeg) in frames.iter().enumerate() {
        output.push(json!({ "type": "input_text", "text": format!("Watch picture {} of {}:", index + 1, frames.len()) }));
        output.push(image(jpeg));
    }
    if let Some(jpeg) = picture {
        output.push(json!({ "type": "input_text", "text": "The screen after the commands:" }));
        output.push(image(jpeg));
    }
    if let Some(jpeg) = zoom {
        output.push(json!({ "type": "input_text", "text": "The enlarged area you asked for:" }));
        output.push(image(jpeg));
    }
    json!({
        "type": "response.item.create",
        "item": { "type": "function_call_output", "call_id": call_id, "output": output },
    })
}

/// Protocol state for one connection.
#[derive(Debug)]
pub struct LiveSession {
    settings: SessionSettings,
    backend_model: String,
    /// The session runs over WebRTC: the voice model sees the screen, its speech comes on a
    /// media track (see [`LiveSession::output_audio`]) and is billed at the video rate.
    over_webrtc: bool,
    /// The last event ids seen, to drop the events a sideband replays when it attaches.
    seen_events: std::collections::VecDeque<String>,
    is_ready: bool,
    /// Backend responses that started and have not ended.
    backend_responses: HashSet<String>,
    /// `act` calls handed to the app whose results have not come back, with the backend
    /// response each belongs to.
    pending_calls: HashMap<String, String>,
    /// The backend response that started last; calls arrive inside it.
    current_response: String,
    /// Backend responses the service confirmed as completed. Only their calls take results.
    completed_responses: HashSet<String>,
    /// Results that wait for their response to complete: the response, then the message.
    held_results: Vec<(String, Value)>,
    /// What the person said since the last finished sentence.
    heard: String,
    last_heard: Option<Instant>,
    sentences: u64,
    /// When the voice model last sent sound or words.
    last_spoken: Option<Instant>,
    /// A reply was reported to the app as started and not yet as ended.
    is_reply_reported: bool,
    /// The session's billed seconds already reported, to turn running totals into steps.
    billed_active: u64,
    billed_paused: u64,
}

impl LiveSession {
    /// Creates the state for a new connection.
    pub fn new(settings: SessionSettings, backend_model: &str) -> Self {
        Self::with_transport(settings, backend_model, false)
    }

    /// Creates the state for a new connection, over WebRTC when `over_webrtc`.
    pub fn with_transport(settings: SessionSettings, backend_model: &str, over_webrtc: bool) -> Self {
        Self {
            settings,
            backend_model: backend_model.to_owned(),
            over_webrtc,
            seen_events: std::collections::VecDeque::new(),
            is_ready: false,
            backend_responses: HashSet::new(),
            pending_calls: HashMap::new(),
            current_response: String::new(),
            completed_responses: HashSet::new(),
            held_results: Vec::new(),
            heard: String::new(),
            last_heard: None,
            sentences: 0,
            last_spoken: None,
            is_reply_reported: false,
            billed_active: 0,
            billed_paused: 0,
        }
    }

    /// True while the backend is working or waits for a result, or the model is speaking. A
    /// session should not be ended while this holds.
    pub fn is_busy(&self, now: Instant) -> bool {
        !self.backend_responses.is_empty()
            || !self.pending_calls.is_empty()
            || !self.held_results.is_empty()
            || self.is_speaking(now)
    }

    fn is_speaking(&self, now: Instant) -> bool {
        self.last_spoken.is_some_and(|last| now.saturating_duration_since(last) < SPEECH_GAP)
    }

    /// The messages to send for one input from the app.
    pub fn outgoing(&mut self, input: EngineInput) -> Vec<Value> {
        match input {
            EngineInput::Audio(samples) => {
                let bytes: Vec<u8> = samples.iter().flat_map(|sample| sample.to_le_bytes()).collect();
                vec![json!({ "type": "session.input_audio.append", "audio": STANDARD.encode(bytes) })]
            }
            EngineInput::CallResult { call_id, report, picture, zoom, frames, should_reply: _ } => {
                // A result is owed for every call, also when the person interrupted: the
                // backend cannot go on without it, and the report says what happened.
                let Some(response) = self.pending_calls.remove(&call_id) else {
                    return Vec::new();
                };
                let output = call_output(&call_id, &report, &frames, picture.as_deref(), zoom.as_deref());
                // A result goes out only once its response is known to have completed: the
                // service keeps no response that failed, and a result for one of its calls
                // would be refused and stay in the way of every later request.
                if !self.completed_responses.contains(&response) {
                    self.held_results.push((response, output));
                    return Vec::new();
                }
                let mut messages = vec![output];
                if self.pending_calls.is_empty() && self.held_results.is_empty() {
                    messages.push(json!({ "type": "response.create" }));
                }
                messages
            }
            EngineInput::Text(text) => vec![thinking(&format!(
                "The user typed this instead of saying it: {text}\nTreat it as said aloud and act on it now."
            ))],
            EngineInput::Context(text) => vec![thinking(&text)],
            // Said aloud by the voice model, which may put it in its own words.
            EngineInput::Commentary(text) => {
                vec![
                    json!({ "type": "session.commentary.append", "delegation_id": null, "content": clip(&text) }),
                ]
            }
            // The app also cancels when a session is renewed; a new session has nothing to stop.
            EngineInput::Cancel if !self.is_busy(Instant::now()) => Vec::new(),
            EngineInput::Cancel => vec![instruction(
                "The user just pressed stop. Stop speaking now and drop the task in progress. When the user speaks again, carry on normally.",
            )],
            EngineInput::Backend(choice) => {
                let (model, effort) = split_backend(&choice);
                let model = if model.is_empty() { DEFAULT_BACKEND_MODEL } else { model };
                // The meter prices the backend's tokens by this name from now on.
                model.clone_into(&mut self.backend_model);
                if !self.is_ready {
                    return Vec::new();
                }
                // Only the backend changes; work already running finishes on the old one.
                vec![json!({
                    "type": "session.update",
                    "session": { "delegation": { "type": "responses", "responses": {
                        "model": model,
                        "reasoning": { "effort": effort },
                    } } },
                })]
            }
            EngineInput::Language(language) => {
                if language == self.settings.language {
                    return Vec::new();
                }
                self.settings.language = language;
                if !self.is_ready {
                    // The session is not started yet; `session.start` carries the language.
                    return Vec::new();
                }
                vec![
                    instruction(&format!(
                        "From now on: {}",
                        voice_instructions(language, self.over_webrtc)
                            .rsplit("# Language\n")
                            .next()
                            .unwrap_or_default()
                    )),
                    json!({
                        "type": "session.update",
                        "session": { "delegation": { "type": "responses", "responses": {
                            "model": self.backend_model,
                            "instructions": backend_instructions(&self.settings),
                        } } },
                    }),
                ]
            }
            // The service hears and pictures the conversation itself: it detects turns, so
            // the app's own turn-taking has nothing to send. Pictures reach the backend with
            // each result instead.
            EngineInput::Picture(_)
            | EngineInput::Reply
            | EngineInput::Discard(_)
            | EngineInput::Words(_)
            | EngineInput::ClearAudio
            | EngineInput::Renew
            | EngineInput::Suspend
            | EngineInput::VideoFrame { .. } => Vec::new(),
        }
    }

    /// Handles one message from the service: the messages to send back and the events for
    /// the app.
    pub fn incoming(&mut self, text: &str, now: Instant) -> (Vec<Value>, Vec<EngineEvent>) {
        let Ok(event) = serde_json::from_str::<Value>(text) else {
            return (Vec::new(), Vec::new());
        };
        let kind = event.get("type").and_then(Value::as_str).unwrap_or_default();
        let mut events = Vec::new();
        let mut outgoing = Vec::new();
        if let Some(id) = event.get("event_id").and_then(Value::as_str) {
            if self.seen_events.iter().any(|seen| seen == id) {
                // Replayed by a sideband that just attached: already handled.
                return (outgoing, events);
            }
            if self.seen_events.len() >= SEEN_EVENTS {
                self.seen_events.pop_front();
            }
            self.seen_events.push_back(id.to_owned());
        }
        match kind {
            // Over WebRTC the speech comes on the media track; a sideband reflects it and the
            // microphone as events too, which must not be played or sent again.
            "session.output_audio.delta" | "session.input_audio.append" if self.over_webrtc => {}
            "session.started" if !self.is_ready => {
                self.is_ready = true;
                events.push(EngineEvent::Ready);
            }
            "session.output_audio.delta" => {
                let samples: Vec<i16> = event
                    .get("delta")
                    .and_then(Value::as_str)
                    .and_then(|delta| STANDARD.decode(delta).ok())
                    .map(|bytes| {
                        bytes.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect()
                    })
                    .unwrap_or_default();
                events.extend(self.output_audio(samples, now));
            }
            "session.output_transcript.delta" => {
                self.spoke(now, &mut events);
                if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                    events.push(EngineEvent::AssistantText(delta.to_owned()));
                }
            }
            "session.input_transcript.delta" => {
                if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                    self.heard.push_str(delta);
                    self.last_heard = Some(now);
                    if !delta.trim().is_empty() {
                        events.push(EngineEvent::PersonSpoke);
                    }
                }
            }
            "session.usage.updated" | "session.closed" => {
                if let Some(usage) = self.billed_step(&event) {
                    events.push(EngineEvent::Usage { model: None, usage });
                }
            }
            "response.event" => {
                if let Some(nested) = event.get("event") {
                    self.backend_event(nested, &mut outgoing, &mut events);
                }
            }
            "error" => {
                let message = event
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("the service reported an error")
                    .to_owned();
                events.push(EngineEvent::Error(message));
            }
            _ => {}
        }
        (outgoing, events)
    }

    /// Speech of the voice model, at [`SAMPLE_RATE`]: the events for the app. Silence is not
    /// passed on: played, it would look like speech to the app, keep the cursor speaking and,
    /// without echo cancellation, mute the microphone.
    pub fn output_audio(&mut self, samples: Vec<i16>, now: Instant) -> Vec<EngineEvent> {
        if samples.iter().all(|sample| sample.unsigned_abs() <= SILENCE_PEAK.unsigned_abs()) {
            return Vec::new();
        }
        let mut events = Vec::new();
        self.spoke(now, &mut events);
        events.push(EngineEvent::Audio(samples));
        events
    }

    /// The voice model made a sound or said a word: a reply has started, if none had.
    fn spoke(&mut self, now: Instant, events: &mut Vec<EngineEvent>) {
        self.last_spoken = Some(now);
        if !std::mem::replace(&mut self.is_reply_reported, true) {
            events.push(EngineEvent::ResponseStarted { is_cancelled: false });
        }
    }

    fn backend_event(&mut self, event: &Value, outgoing: &mut Vec<Value>, events: &mut Vec<EngineEvent>) {
        let kind = event.get("type").and_then(Value::as_str).unwrap_or_default();
        let response_id =
            || event.pointer("/response/id").and_then(Value::as_str).unwrap_or("response").to_owned();
        match kind {
            "response.created" => {
                self.backend_responses.insert(response_id());
                self.current_response = response_id();
                self.is_reply_reported = true;
                // Also when a reply is already shown: a new step of the backend is the reply
                // the app waits for after a result.
                events.push(EngineEvent::ResponseStarted { is_cancelled: false });
            }
            "response.completed" | "response.failed" | "response.incomplete" | "response.cancelled" => {
                let id = response_id();
                self.backend_responses.remove(&id);
                if kind == "response.completed" {
                    self.completed_responses.insert(id.clone());
                    let (ready, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_results)
                        .into_iter()
                        .partition(|(response, _)| *response == id);
                    self.held_results = waiting;
                    let has_sent = !ready.is_empty();
                    outgoing.extend(ready.into_iter().map(|(_, output)| output));
                    if has_sent && self.pending_calls.is_empty() && self.held_results.is_empty() {
                        outgoing.push(json!({ "type": "response.create" }));
                    }
                } else {
                    // A response that did not complete is not kept by the service, so its calls
                    // no longer exist. The app stops carrying them out, and results already
                    // waiting are dropped.
                    self.held_results.retain(|(response, _)| *response != id);
                    let lost: Vec<String> = self
                        .pending_calls
                        .iter()
                        .filter(|(_, response)| **response == id)
                        .map(|(call, _)| call.clone())
                        .collect();
                    for call_id in lost {
                        self.pending_calls.remove(&call_id);
                        events.push(EngineEvent::CallAborted { call_id });
                    }
                }
                if let Some(usage) = event.get("response").and_then(cost::from_response) {
                    events.push(EngineEvent::Usage { model: Some(self.backend_model.clone()), usage });
                }
                if kind == "response.failed" {
                    let message = event
                        .pointer("/response/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("the backend could not finish the task");
                    events.push(EngineEvent::Error(format!("backend: {message}")));
                }
            }
            "response.output_item.done" => {
                let Some(item) = event.get("item") else { return };
                if item.get("type").and_then(Value::as_str) != Some("function_call") {
                    return;
                }
                let call_id = item.get("call_id").and_then(Value::as_str).unwrap_or_default().to_owned();
                if call_id.is_empty() {
                    return;
                }
                if item.get("name").and_then(Value::as_str) != Some(TOOL_NAME) {
                    // Only `act` exists; anything else gets an answer so the backend can go on.
                    let report = format!("there is no such tool; use `{TOOL_NAME}`");
                    outgoing.push(call_output(&call_id, &report, &[], None, None));
                    if self.pending_calls.is_empty() {
                        outgoing.push(json!({ "type": "response.create" }));
                    }
                    return;
                }
                let arguments = item.get("arguments").and_then(Value::as_str).unwrap_or_default();
                let commands = serde_json::from_str::<Value>(arguments).ok().and_then(|arguments| {
                    arguments.get("commands").and_then(Value::as_str).map(str::to_owned)
                });
                self.pending_calls.insert(call_id.clone(), self.current_response.clone());
                for line in commands.as_deref().unwrap_or_default().lines() {
                    let line = line.trim_end();
                    if !line.trim().is_empty() {
                        events.push(EngineEvent::CommandLine {
                            call_id: call_id.clone(),
                            line: line.to_owned(),
                        });
                    }
                }
                events.push(EngineEvent::CallFinished { call_id, is_complete: commands.is_some() });
            }
            "error" => {
                let message =
                    event.get("message").and_then(Value::as_str).unwrap_or("the backend reported an error");
                events.push(EngineEvent::Error(format!("backend: {message}")));
            }
            _ => {}
        }
    }

    /// Turns the running totals of a usage report into the seconds since the last one.
    fn billed_step(&mut self, event: &Value) -> Option<Usage> {
        let usage = event.get("usage")?;
        let total = usage.get("seconds").and_then(Value::as_u64)?;
        // Without a breakdown, the standby time is what was last reported, and the rest active.
        let paused = usage.get("paused_seconds").and_then(Value::as_u64).unwrap_or(self.billed_paused);
        let active =
            usage.get("active_seconds").and_then(Value::as_u64).unwrap_or(total.saturating_sub(paused));
        let (active_seconds, paused_seconds) =
            (active.saturating_sub(self.billed_active), paused.saturating_sub(self.billed_paused));
        self.billed_active = self.billed_active.max(active);
        self.billed_paused = self.billed_paused.max(paused);
        (active_seconds > 0 || paused_seconds > 0).then_some(Usage::Live {
            active_seconds,
            paused_seconds,
            with_video: self.over_webrtc,
        })
    }

    /// Called every [`TICK`]: reports a finished sentence of the person after a quiet
    /// moment, and the end of a reply once nothing is spoken or worked on.
    pub fn tick(&mut self, now: Instant) -> Vec<EngineEvent> {
        let mut events = Vec::new();
        let is_sentence_over =
            self.last_heard.is_some_and(|last| now.saturating_duration_since(last) >= SENTENCE_GAP);
        if is_sentence_over && !self.heard.trim().is_empty() {
            self.sentences += 1;
            events.push(EngineEvent::UserText {
                item_id: format!("live-{}", self.sentences),
                text: std::mem::take(&mut self.heard),
            });
            self.last_heard = None;
        }
        let is_working = !self.backend_responses.is_empty() || self.is_speaking(now);
        if self.is_reply_reported && !is_working {
            self.is_reply_reported = false;
            events.push(EngineEvent::ResponseDone {
                status: "completed".to_owned(),
                is_followup_requested: false,
            });
        }
        events
    }
}

/// The backend model and its reasoning effort for a session: from `backend_model`, which may
/// be `MODEL` or `MODEL:EFFORT`, else the defaults.
pub fn backend_of(config: &RealtimeConfig) -> (String, String) {
    let (model, effort) = split_backend(&config.backend_model);
    let model = if model.is_empty() { DEFAULT_BACKEND_MODEL } else { model };
    (model.to_owned(), effort.to_owned())
}

/// Runs one session and says why it ended, like [`crate::realtime::run_session`].
///
/// # Errors
/// Returns an error when the connection cannot be opened, the service does not start the
/// session in time, or the connection breaks.
pub async fn run_session(
    config: RealtimeConfig,
    inputs: &mut UnboundedReceiver<EngineInput>,
    on_event: &mut (dyn FnMut(EngineEvent) -> bool + Send),
) -> Result<SessionEnd, EngineError> {
    const SETUP_TIMEOUT: Duration = Duration::from_secs(15);
    const SEND_TIMEOUT: Duration = Duration::from_secs(15);
    const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
    const RENEWAL_GRACE: Duration = Duration::from_secs(4 * 60);

    let (backend_model, backend_effort) = backend_of(&config);
    let mut request =
        ENDPOINT.into_client_request().map_err(|error| EngineError::Connection(error.to_string()))?;
    let key: &ApiKey = &config.api_key;
    let mut bearer =
        HeaderValue::from_str(&format!("Bearer {}", key.expose())).map_err(|_| EngineError::InvalidKey)?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, bearer);

    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (socket, _) = tokio::time::timeout(SETUP_TIMEOUT, tokio_tungstenite::connect_async(request))
        .await
        .map_err(|_| EngineError::Connection("the service did not answer in time".to_owned()))?
        .map_err(|error| EngineError::Connection(error.to_string()))?;
    let (mut writer, mut reader) = socket.split();

    let mut session = LiveSession::new(config.settings.clone(), &backend_model);
    let start = json!({
        "type": "session.start",
        "session": session_config_with(&config.model, &config.settings, &backend_model, &backend_effort, false, &config.speech_eagerness, None),
    });
    let send = |message: Value| Message::Text(message.to_string().into());
    trace("->", "session.start");
    tokio::time::timeout(SEND_TIMEOUT, writer.send(send(start)))
        .await
        .map_err(|_| EngineError::Connection("the service did not accept the session in time".to_owned()))?
        .map_err(|error| EngineError::Connection(error.to_string()))?;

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

    let end = loop {
        let mut events = Vec::new();
        let outgoing: Vec<Value> = tokio::select! {
            () = &mut time_limit, if !is_renewal_due => {
                is_renewal_due = true;
                Vec::new()
            }
            () = &mut hard_limit => break SessionEnd::TimeLimit,
            () = &mut ready_deadline, if !is_ready => {
                return Err(EngineError::Connection("the service did not start the session in time".to_owned()));
            }
            _ = ticks.tick() => {
                events = session.tick(Instant::now());
                Vec::new()
            }
            input = inputs.recv() => match input {
                Some(EngineInput::Renew) => {
                    is_renewal_due = true;
                    is_renewal_requested = true;
                    Vec::new()
                }
                // A session costs by the minute even in silence, so it ends now; the app
                // starts a new one when listening resumes.
                Some(EngineInput::Suspend) => break SessionEnd::Paused,
                Some(input) => session.outgoing(input),
                None => break SessionEnd::InputsClosed,
            },
            message = reader.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    trace("<-", text.as_str());
                    if text.as_str().contains("\"session.closed\"") {
                        let (_, closing) = session.incoming(text.as_str(), Instant::now());
                        for event in closing {
                            let _ = on_event(event);
                        }
                        break SessionEnd::ServerClosed;
                    }
                    let (outgoing, new_events) = session.incoming(text.as_str(), Instant::now());
                    events = new_events;
                    outgoing
                }
                Some(Ok(Message::Close(_))) | None => break SessionEnd::ServerClosed,
                Some(Ok(_)) => Vec::new(),
                Some(Err(error)) => return Err(EngineError::Connection(error.to_string())),
            },
        };
        for event in events {
            is_ready |= matches!(event, EngineEvent::Ready);
            if !on_event(event) {
                return Ok(SessionEnd::InputsClosed);
            }
        }
        for message in outgoing {
            trace("->", message.get("type").and_then(Value::as_str).unwrap_or_default());
            tokio::time::timeout(SEND_TIMEOUT, writer.send(send(message)))
                .await
                .map_err(|_| {
                    EngineError::Connection("the service did not accept a message in time".to_owned())
                })?
                .map_err(|error| EngineError::Connection(error.to_string()))?;
        }
        if is_renewal_due && !session.is_busy(Instant::now()) {
            break if is_renewal_requested { SessionEnd::Renewed } else { SessionEnd::TimeLimit };
        }
    };
    // `session.close` ends billing at once instead of when the service notices the socket is
    // gone. Its answer, `session.closed`, confirms it and carries the final billed seconds,
    // so it is awaited briefly; the session is over either way.
    if end != SessionEnd::ServerClosed {
        trace("->", "session.close");
        let _ =
            tokio::time::timeout(CLOSE_TIMEOUT, writer.send(send(json!({ "type": "session.close" })))).await;
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
            while let Some(Ok(message)) = reader.next().await {
                let Message::Text(text) = message else { continue };
                if !text.as_str().contains("\"session.closed\"") {
                    continue;
                }
                trace("<-", text.as_str());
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
    Ok(end)
}

/// With `OSD_LIVE_TRACE` set, prints what goes to and comes from the service to standard
/// error, for trying the protocol out: messages from the service without their audio, and
/// only the type of the app's own, whose pictures would fill the screen.
pub(crate) fn trace(direction: &str, text: &str) {
    static IS_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*IS_ON.get_or_init(|| std::env::var_os("OSD_LIVE_TRACE").is_some())
        || text.contains("output_audio.delta")
    {
        return;
    }
    let shown: String = text.chars().take(600).collect();
    eprintln!("{direction} {shown}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(language: Language) -> SessionSettings {
        SessionSettings { instructions: "COMMANDS".to_owned(), voice: "alloy".to_owned(), language }
    }

    fn started() -> (LiveSession, Instant) {
        let mut session = LiveSession::new(settings(Language::Italian), DEFAULT_BACKEND_MODEL);
        let now = Instant::now();
        let (_, events) = session.incoming(r#"{"type":"session.started","session":{"id":"live_1"}}"#, now);
        assert_eq!(events, vec![EngineEvent::Ready]);
        (session, now)
    }

    fn backend(event: &Value) -> String {
        json!({ "type": "response.event", "delegation_id": "del_1", "event": event }).to_string()
    }

    #[test]
    fn the_default_backend_comes_first_in_the_menu() {
        assert_eq!(BACKEND_MODELS[0].0, DEFAULT_BACKEND_MODEL);
        assert_eq!(EFFORTS[0], DEFAULT_BACKEND_EFFORT);
        assert_eq!(split_backend("gpt-6-luna"), ("gpt-6-luna", "low"));
        assert_eq!(split_backend("gpt-6-luna:"), ("gpt-6-luna", "low"));
        assert_eq!(split_backend(" gpt-6.3-astra:medium "), ("gpt-6.3-astra", "medium"));
    }

    #[test]
    fn reactivity_and_standby_go_in_the_settings_and_standby_only_over_webrtc() {
        let settings = settings(Language::Italian);
        let webrtc =
            session_config_with("gpt-live-1.2", &settings, "gpt-6-luna", "low", true, "high", Some(90));
        assert_eq!(webrtc["speech_eagerness"], "high");
        assert_eq!(webrtc["wake_policy"]["type"], "speech");
        assert_eq!(webrtc["idle_timeout_s"], 60, "clamped to the service's range");
        let socket = session_config_with("gpt-live-1.2", &settings, "gpt-6-luna", "low", false, "", Some(30));
        assert_eq!(socket["speech_eagerness"], "medium");
        assert!(socket.get("wake_policy").is_none() && socket.get("idle_timeout_s").is_none());
    }

    #[test]
    fn only_gpt_live_models_use_this_engine() {
        assert!(is_live_model("gpt-live-1.2"));
        assert!(!is_live_model("gpt-realtime-2.1"));
    }

    #[test]
    fn the_start_message_sets_voice_format_and_the_backend_tool() {
        let start =
            session_start("gpt-live-1.2", &settings(Language::Italian), DEFAULT_BACKEND_MODEL, "medium");
        assert_eq!(start["type"], "session.start");
        assert_eq!(start["session"]["model"], "gpt-live-1.2");
        assert_eq!(start["session"]["audio"]["output"]["voice"], "alloy");
        assert_eq!(start["session"]["audio"]["format"]["rate"], 24_000);
        let delegation = &start["session"]["delegation"];
        assert_eq!(delegation["type"], "responses");
        assert_eq!(delegation["responses"]["model"], DEFAULT_BACKEND_MODEL);
        assert_eq!(delegation["responses"]["reasoning"]["effort"], "medium");
        assert_eq!(delegation["responses"]["tools"][0]["name"], TOOL_NAME);
        let backend = delegation["responses"]["instructions"].as_str().expect("instructions");
        assert!(backend.starts_with("COMMANDS"));
        assert!(backend.contains("Speak Italian"));
        let voice = start["session"]["instructions"].as_str().expect("instructions");
        assert!(voice.contains("Delegate at once"));
        assert!(voice.contains("watching or following something"));
        assert!(backend.contains("`say TEXT`") && backend.contains("then `watch 6`"));
        assert!(voice.contains("Speak Italian"));
        assert!(!voice.contains("command language"), "{voice}");
    }

    #[test]
    fn an_act_call_becomes_command_lines_and_its_result_resumes_the_backend() {
        let (mut session, now) = started();
        let (_, events) =
            session.incoming(&backend(&json!({"type":"response.created","response":{"id":"resp_1"}})), now);
        assert_eq!(events, vec![EngineEvent::ResponseStarted { is_cancelled: false }]);
        let call = json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"call_1","name":"act","arguments":"{\"commands\":\"click on the search field\\npress return\\n\"}"}});
        let (outgoing, events) = session.incoming(&backend(&call), now);
        assert!(outgoing.is_empty());
        assert_eq!(
            events,
            vec![
                EngineEvent::CommandLine {
                    call_id: "call_1".to_owned(),
                    line: "click on the search field".to_owned()
                },
                EngineEvent::CommandLine { call_id: "call_1".to_owned(), line: "press return".to_owned() },
                EngineEvent::CallFinished { call_id: "call_1".to_owned(), is_complete: true },
            ]
        );
        let done = json!({"type":"response.completed","response":{"id":"resp_1","usage":{"input_tokens":1000,"output_tokens":10}}});
        let (_, events) = session.incoming(&backend(&done), now);
        assert!(
            matches!(&events[..], [EngineEvent::Usage { model: Some(model), .. }] if model == DEFAULT_BACKEND_MODEL)
        );
        assert!(session.is_busy(now), "a result is still owed");
        let messages = session.outgoing(EngineInput::CallResult {
            call_id: "call_1".to_owned(),
            report: "2 commands ran.".to_owned(),
            picture: Some(vec![0xff, 0xd8]),
            zoom: None,
            frames: Vec::new(),
            should_reply: true,
        });
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["item"]["type"], "function_call_output");
        assert_eq!(messages[0]["item"]["call_id"], "call_1");
        assert_eq!(messages[0]["item"]["output"][2]["image_url"], "data:image/jpeg;base64,/9g=");
        assert_eq!(messages[1]["type"], "response.create");
        assert!(!session.is_busy(now));
        // A result for an unknown call sends nothing.
        assert!(
            session
                .outgoing(EngineInput::CallResult {
                    call_id: "call_1".to_owned(),
                    report: String::new(),
                    picture: None,
                    zoom: None,
                    frames: Vec::new(),
                    should_reply: true,
                })
                .is_empty()
        );
    }

    #[test]
    fn a_failed_backend_response_drops_its_calls() {
        let (mut session, now) = started();
        session.incoming(&backend(&json!({"type":"response.created","response":{"id":"resp_1"}})), now);
        let call = json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"call_1","name":"act","arguments":"{\"commands\":\"press space\"}"}});
        session.incoming(&backend(&call), now);
        let failed = json!({"type":"response.failed","response":{"id":"resp_1","error":{"message":"You have no credits remaining."}}});
        let (_, events) = session.incoming(&backend(&failed), now);
        assert_eq!(
            events,
            vec![
                EngineEvent::CallAborted { call_id: "call_1".to_owned() },
                EngineEvent::Error("backend: You have no credits remaining.".to_owned()),
            ]
        );
        // The result that the app may still send goes nowhere.
        assert!(
            session
                .outgoing(EngineInput::CallResult {
                    call_id: "call_1".to_owned(),
                    report: "1 commands ran.".to_owned(),
                    picture: None,
                    zoom: None,
                    frames: Vec::new(),
                    should_reply: true,
                })
                .is_empty()
        );
        assert!(!session.is_busy(now));
    }

    #[test]
    fn a_result_waits_for_its_response_to_complete() {
        let (mut session, now) = started();
        session.incoming(&backend(&json!({"type":"response.created","response":{"id":"resp_1"}})), now);
        let call = json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"call_1","name":"act","arguments":"{\"commands\":\"\"}"}});
        session.incoming(&backend(&call), now);
        let result = EngineInput::CallResult {
            call_id: "call_1".to_owned(),
            report: "0 commands ran.".to_owned(),
            picture: None,
            zoom: None,
            frames: Vec::new(),
            should_reply: true,
        };
        assert!(session.outgoing(result).is_empty(), "held until the response completes");
        assert!(session.is_busy(now));
        let done = json!({"type":"response.completed","response":{"id":"resp_1"}});
        let (outgoing, _) = session.incoming(&backend(&done), now);
        assert_eq!(outgoing.len(), 2);
        assert_eq!(outgoing[0]["item"]["call_id"], "call_1");
        assert_eq!(outgoing[1]["type"], "response.create");
        assert!(!session.is_busy(now));
    }

    #[test]
    fn empty_commands_only_ask_for_a_picture() {
        let (mut session, now) = started();
        let call = json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"c","name":"act","arguments":"{\"commands\":\"\"}"}});
        let (_, events) = session.incoming(&backend(&call), now);
        assert_eq!(events, vec![EngineEvent::CallFinished { call_id: "c".to_owned(), is_complete: true }]);
    }

    #[test]
    fn another_tool_is_answered_at_once() {
        let (mut session, now) = started();
        let call = json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"c","name":"other","arguments":"{}"}});
        let (outgoing, events) = session.incoming(&backend(&call), now);
        assert!(events.is_empty());
        assert_eq!(outgoing[0]["item"]["call_id"], "c");
        assert_eq!(outgoing[1]["type"], "response.create");
    }

    #[test]
    fn speech_starts_a_reply_that_ends_after_a_quiet_moment() {
        let (mut session, now) = started();
        let (_, events) =
            session.incoming(r#"{"type":"session.output_transcript.delta","delta":"Fatto."}"#, now);
        assert_eq!(
            events,
            vec![
                EngineEvent::ResponseStarted { is_cancelled: false },
                EngineEvent::AssistantText("Fatto.".to_owned())
            ]
        );
        let (_, events) =
            session.incoming(r#"{"type":"session.output_audio.delta","delta":"6AMY/A=="}"#, now);
        assert_eq!(events, vec![EngineEvent::Audio(vec![1000, -1000])]);
        assert!(session.tick(now + Duration::from_millis(500)).is_empty());
        assert_eq!(
            session.tick(now + SPEECH_GAP),
            vec![EngineEvent::ResponseDone { status: "completed".to_owned(), is_followup_requested: false }]
        );
        assert!(session.tick(now + SPEECH_GAP * 2).is_empty());
    }

    #[test]
    fn silence_from_the_service_is_not_speech() {
        let (mut session, now) = started();
        // Four zero samples, then four near-silent ones.
        let (_, events) =
            session.incoming(r#"{"type":"session.output_audio.delta","delta":"AAAAAAAAAAA="}"#, now);
        assert!(events.is_empty());
        let (_, events) =
            session.incoming(r#"{"type":"session.output_audio.delta","delta":"AQD//wIA/v8="}"#, now);
        assert!(events.is_empty());
        assert!(!session.is_busy(now));
    }

    #[test]
    fn what_the_person_says_is_reported_after_a_pause() {
        let (mut session, now) = started();
        session.incoming(
            r#"{"type":"session.input_transcript.delta","delta":"Apri ","start_ms":0,"end_ms":1}"#,
            now,
        );
        session.incoming(
            r#"{"type":"session.input_transcript.delta","delta":"Safari.","start_ms":1,"end_ms":2}"#,
            now,
        );
        assert!(session.tick(now + Duration::from_millis(300)).is_empty());
        assert_eq!(
            session.tick(now + SENTENCE_GAP),
            vec![EngineEvent::UserText { item_id: "live-1".to_owned(), text: "Apri Safari.".to_owned() }]
        );
    }

    #[test]
    fn watch_pictures_go_before_the_screen_now_and_say_is_spoken() {
        let output = call_output("c", "report", &[vec![1], vec![2]], Some(&[3]), None);
        let items = output["item"]["output"].as_array().expect("output");
        assert_eq!(items[1]["text"], "Watch picture 1 of 2:");
        assert_eq!(items[2]["image_url"], "data:image/jpeg;base64,AQ==");
        assert_eq!(items[4]["image_url"], "data:image/jpeg;base64,Ag==");
        assert_eq!(items[6]["image_url"], "data:image/jpeg;base64,Aw==");
        let (mut session, _) = started();
        let said = session.outgoing(EngineInput::Commentary("Ora corre.".to_owned()));
        assert_eq!(said[0]["type"], "session.commentary.append");
        assert_eq!(said[0]["content"], "Ora corre.");
    }

    #[test]
    fn words_of_the_person_are_reported_at_once() {
        let (mut session, now) = started();
        let (_, events) = session.incoming(
            r#"{"type":"session.input_transcript.delta","delta":" ","start_ms":0,"end_ms":1}"#,
            now,
        );
        assert!(events.is_empty());
        let (_, events) = session.incoming(
            r#"{"type":"session.input_transcript.delta","delta":"basta","start_ms":1,"end_ms":2}"#,
            now,
        );
        assert_eq!(events, vec![EngineEvent::PersonSpoke]);
    }

    #[test]
    fn running_usage_totals_become_steps() {
        let (mut session, now) = started();
        let (_, events) = session.incoming(r#"{"type":"session.usage.updated","usage":{"seconds":30}}"#, now);
        assert_eq!(
            events,
            vec![EngineEvent::Usage {
                model: None,
                usage: Usage::Live { active_seconds: 30, paused_seconds: 0, with_video: false }
            }]
        );
        let (_, events) = session.incoming(
            r#"{"type":"session.usage.updated","usage":{"seconds":50,"active_seconds":40,"paused_seconds":10}}"#,
            now,
        );
        assert_eq!(
            events,
            vec![EngineEvent::Usage {
                model: None,
                usage: Usage::Live { active_seconds: 10, paused_seconds: 10, with_video: false }
            }]
        );
        let (_, events) = session.incoming(r#"{"type":"session.usage.updated","usage":{"seconds":50}}"#, now);
        assert!(events.is_empty());
    }

    #[test]
    fn a_new_language_is_appended_and_given_to_the_backend() {
        let (mut session, _) = started();
        let messages = session.outgoing(EngineInput::Language(Language::English));
        assert_eq!(messages[0]["type"], "session.instructions.append");
        assert!(messages[0]["content"].as_str().is_some_and(|text| text.contains("Speak English")));
        assert_eq!(messages[1]["type"], "session.update");
        assert!(
            messages[1]["session"]["delegation"]["responses"]["instructions"]
                .as_str()
                .is_some_and(|text| text.contains("Speak English"))
        );
        assert!(session.outgoing(EngineInput::Language(Language::English)).is_empty());
    }

    #[test]
    fn a_new_backend_is_set_without_a_new_session() {
        let (mut session, now) = started();
        let messages = session.outgoing(EngineInput::Backend("gpt-6-luna:medium".to_owned()));
        assert_eq!(messages[0]["type"], "session.update");
        let responses = &messages[0]["session"]["delegation"]["responses"];
        assert_eq!(responses["model"], "gpt-6-luna");
        assert_eq!(responses["reasoning"]["effort"], "medium");
        let done = json!({"type":"response.completed","response":{"id":"r","usage":{"input_tokens":10,"output_tokens":1}}});
        let (_, events) = session.incoming(&backend(&done), now);
        assert!(
            matches!(&events[..], [EngineEvent::Usage { model: Some(model), .. }] if model == "gpt-6-luna")
        );
    }

    #[test]
    fn stop_and_typed_text_go_to_the_voice_model() {
        let (mut session, _) = started();
        assert!(session.outgoing(EngineInput::Cancel).is_empty(), "nothing to stop");
        session.incoming(r#"{"type":"session.output_transcript.delta","delta":"Sto"}"#, Instant::now());
        assert_eq!(session.outgoing(EngineInput::Cancel)[0]["type"], "session.instructions.append");
        let typed = session.outgoing(EngineInput::Text("apri Safari".to_owned()));
        assert_eq!(typed[0]["type"], "session.thinking.append");
        assert_eq!(typed[0]["delegation_id"], Value::Null);
        assert!(session.outgoing(EngineInput::Reply).is_empty());
    }

    #[test]
    fn long_context_keeps_its_end() {
        let text = "a".repeat(MAX_APPEND_CHARS) + "END";
        let clipped = clip(&text);
        assert_eq!(clipped.chars().count(), MAX_APPEND_CHARS);
        assert!(clipped.ends_with("END"));
    }

    #[test]
    fn an_error_reaches_the_app() {
        let (mut session, now) = started();
        let (_, events) = session
            .incoming(r#"{"type":"error","error":{"type":"invalid_request_error","message":"bad"}}"#, now);
        assert_eq!(events, vec![EngineEvent::Error("bad".to_owned())]);
    }
}
