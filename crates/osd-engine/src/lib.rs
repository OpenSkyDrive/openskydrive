//! The engine: a realtime voice model that listens, looks at pictures of the screen, speaks,
//! and issues command-language lines.
//!
//! [`session::Session`] holds the protocol logic with no I/O, so it is tested directly.
//! [`realtime::run`] connects it to the OpenAI Realtime API over a WebSocket.

pub mod cost;
pub mod gpt_live;
pub mod instructions;
pub mod key_check;
pub mod language;
pub mod line_stream;
pub mod live_webrtc;
pub mod locate;
pub mod protocol;
pub mod realtime;
pub mod session;
pub mod task;
pub mod update;
pub mod wake;
pub mod wake_cache;
pub mod wake_gate;

/// Samples per second of all audio exchanged with the engine: mono, signed 16-bit.
pub const SAMPLE_RATE: u32 = 24_000;

pub use language::Language;

/// Something the app sends to the engine.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineInput {
    /// Microphone audio at [`SAMPLE_RATE`].
    Audio(Vec<i16>),
    /// A fresh picture of the screen, as JPEG bytes.
    Picture(Vec<u8>),
    /// The outcome of one batch of commands, with a picture taken afterwards.
    CallResult {
        /// The call this answers.
        call_id: String,
        /// What happened, in plain text for the model.
        report: String,
        /// The screen after the commands ran.
        picture: Option<Vec<u8>>,
        /// An enlarged picture of one area, when the batch asked for one.
        zoom: Option<Vec<u8>>,
        /// Pictures taken by a `watch`, oldest first; the report says when.
        frames: Vec<Vec<u8>>,
        /// Whether the model should reply now. False when the person interrupted and is
        /// already speaking, so their words decide what happens next.
        should_reply: bool,
    },
    /// A picture of the screen for the live video, as rows of red, green, blue and one unused
    /// byte per pixel. Only a session over WebRTC uses it.
    VideoFrame {
        /// The pixels, `width * 4` bytes per row.
        rgbx: Vec<u8>,
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
    },
    /// With GPT-Live: hand the work on the screen to this backend from now on, as `MODEL` or
    /// `MODEL:EFFORT`, without a new session. Later sessions take it from the app.
    Backend(String),
    /// A short update for the voice model to say aloud while the work goes on (`say`).
    Commentary(String),
    /// Typed text from the person, used instead of speech.
    Text(String),
    /// Background for the model, such as what was said before a reconnect. No reply is
    /// requested.
    Context(String),
    /// Stop whatever the model is currently saying or doing.
    Cancel,
    /// The person said something: ask the model to reply, also right after a
    /// [`EngineInput::Cancel`].
    Reply,
    /// Remove a piece of microphone audio from the conversation, because it was only noise.
    Discard(String),
    /// Words the person said, given as text because they were heard before the microphone
    /// went to the model. No reply is requested: that comes when they stop speaking.
    Words(String),
    /// Forget microphone audio sent but not yet taken into the conversation, because the
    /// assistant went to sleep in the middle of it.
    ClearAudio,
    /// Listen and speak in this language from now on, also in later sessions.
    Language(language::Language),
    /// End this connection at the next quiet moment, so that the next one starts with
    /// settings that cannot change during a session, such as the voice.
    Renew,
    /// The person paused listening. A session billed by the minute ends now; one billed by
    /// the token stays open, since silence costs it nothing.
    Suspend,
}

/// Something the engine tells the app.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// The session is configured and ready for audio.
    Ready,
    /// Speech detection heard a sound. It may be the person speaking or just noise.
    SpeechStarted,
    /// The sound ended. No reply is started for it: the app asks with
    /// [`EngineInput::Reply`] or drops it with [`EngineInput::Discard`].
    SpeechStopped {
        /// The conversation item the sound was stored as.
        item_id: String,
    },
    /// Speech from the model at [`SAMPLE_RATE`].
    Audio(Vec<i16>),
    /// A piece of what the model is saying, as text.
    AssistantText(String),
    /// What the person said, as text.
    UserText {
        /// The conversation item the words belong to.
        item_id: String,
        /// The words; empty when nothing could be made out.
        text: String,
    },
    /// One complete command-language line, to execute now.
    CommandLine {
        /// The call the line belongs to.
        call_id: String,
        /// The line, without its line ending.
        line: String,
    },
    /// The model finished sending a batch of commands and is waiting for its result.
    CallFinished {
        /// The call that finished.
        call_id: String,
        /// False when the batch's text was cut off or malformed, so lines after the last
        /// [`EngineEvent::CommandLine`] were lost.
        is_complete: bool,
    },
    /// A batch was cut off before it was complete, because its reply was cancelled. No result
    /// is expected; held input should be released.
    CallAborted {
        /// The call that was cut off.
        call_id: String,
    },
    /// The model started a reply.
    ResponseStarted {
        /// True when the reply was requested before the person interrupted and is being
        /// cancelled straight away; whatever it still sends must be ignored.
        is_cancelled: bool,
    },
    /// The model finished a reply. `status` is `completed`, `cancelled`, `failed` or `incomplete`.
    ResponseDone {
        /// How the reply ended.
        status: String,
        /// True when another reply has already been requested, so the model is not idle.
        is_followup_requested: bool,
    },
    /// The person said words, as the service heard them. Only GPT-Live reports this; it is
    /// how a `watch` learns that the person spoke, since that service detects turns itself.
    PersonSpoke,
    /// The service reported what one request, or a stretch of a session, used.
    Usage {
        /// The model that did the work, when it is not the session's own model.
        model: Option<String>,
        /// What was used.
        usage: cost::Usage,
    },
    /// The service reported a problem. The session continues.
    Error(String),
}

/// Why a session ended abnormally.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The API key contains characters that cannot be sent in a header.
    #[error("The API key is not valid for an HTTP header.")]
    InvalidKey,
    /// The connection could not be opened or broke.
    #[error("Connection to the realtime service failed: {0}")]
    Connection(String),
}
