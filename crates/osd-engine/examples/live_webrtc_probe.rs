//! Tries GPT-Live over WebRTC without a microphone: sends a still screenshot as the live
//! video, asks what is on the screen (the voice model should answer from the video), then asks
//! for an action (which goes to the backend; every `act` call is answered with the picture).
//! Silence stands in for the microphone.
//!
//! `OPENAI_API_KEY=... cargo run -p osd-engine --example live_webrtc_probe -- screen.jpg [seconds]`

use osd_engine::protocol::SessionSettings;
use osd_engine::realtime::{ApiKey, RealtimeConfig};
use osd_engine::{EngineEvent, EngineInput, Language, gpt_live, instructions, live_webrtc};
use std::time::{Duration, Instant};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a JPEG picture of the screen");
    let seconds: u64 = args.next().and_then(|text| text.parse().ok()).unwrap_or(45);
    let jpeg = std::fs::read(&path).expect("readable picture");
    let picture = image::load_from_memory(&jpeg).expect("a JPEG").to_rgba8();
    let (width, height) = (picture.width() & !1, picture.height() & !1);
    let rgbx = image::imageops::crop_imm(&picture, 0, 0, width, height).to_image().into_raw();
    let config = RealtimeConfig {
        api_key: ApiKey::new(&std::env::var("OPENAI_API_KEY").expect("OPENAI_API_KEY")),
        model: "gpt-live-1.2".to_owned(),
        settings: SessionSettings {
            instructions: instructions::build(width, height, false),
            voice: "alloy".to_owned(),
            language: Language::English,
        },
        backend_model: std::env::var("OSD_BACKEND_MODEL")
            .unwrap_or_else(|_| gpt_live::DEFAULT_BACKEND_MODEL.to_owned()),
        speech_eagerness: String::new(),
        standby_seconds: std::env::var("OSD_STANDBY").ok().and_then(|s| s.parse().ok()),
        max_session: None,
    };
    let (inputs, mut queue) = tokio::sync::mpsc::unbounded_channel();
    let started = Instant::now();
    let feeder = inputs.clone();
    let mut spoken = String::new();
    let mut audio = 0_usize;
    let mut on_event = move |event: EngineEvent| {
        let at = started.elapsed().as_secs_f64();
        match event {
            EngineEvent::Ready if std::env::var_os("OSD_STANDBY").is_some() => {
                eprintln!("{at:5.1} ready (standby test: no typed questions)")
            }
            EngineEvent::Ready => {
                eprintln!("{at:5.1} ready");
                let feeder = feeder.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    eprintln!("asking what is on the screen");
                    let _ = feeder
                        .send(EngineInput::Text("What do you see on the screen? One sentence.".to_owned()));
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    eprintln!("asking for an action");
                    let _ = feeder.send(EngineInput::Text("Open the Apple menu at the top left.".to_owned()));
                });
            }
            EngineEvent::Audio(samples) => audio += samples.len(),
            EngineEvent::AssistantText(text) => spoken.push_str(&text),
            EngineEvent::CommandLine { line, .. } => eprintln!("{at:5.1} command: {line}"),
            EngineEvent::CallFinished { call_id, .. } => {
                eprintln!("{at:5.1} call finished; answering with the picture ({} KB)", jpeg.len() / 1024);
                let _ = feeder.send(EngineInput::CallResult {
                    call_id,
                    report: "Ran. The Apple menu is open.".to_owned(),
                    picture: Some(jpeg.clone()),
                    zoom: None,
                    frames: Vec::new(),
                    should_reply: true,
                });
            }
            EngineEvent::ResponseDone { .. } => {
                if !spoken.trim().is_empty() {
                    eprintln!("{at:5.1} said: {spoken:?} ({:.1} s of voice so far)", audio as f64 / 24_000.0);
                }
                spoken.clear();
            }
            EngineEvent::ResponseStarted { .. } | EngineEvent::PersonSpoke => {}
            other => eprintln!("{at:5.1} {other:?}"),
        }
        true
    };
    // The microphone (silence) and the video (the still picture, twice a second).
    // `OSD_SPEECH_WAV` (24 kHz mono 16-bit WAV) is spoken into the microphone after 20 s,
    // to try waking a session from standby (`OSD_STANDBY`).
    let speech: Vec<i16> = std::env::var("OSD_SPEECH_WAV")
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| {
            let start = bytes.windows(4).position(|window| window == b"data")? + 8;
            Some(bytes[start..].chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect())
        })
        .unwrap_or_default();
    let microphone = inputs.clone();
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_millis(40));
        let mut spoken = 0;
        loop {
            ticks.tick().await;
            let chunk = if started.elapsed() >= Duration::from_secs(20) && spoken < speech.len() {
                if spoken == 0 {
                    eprintln!("{:5.1} speaking into the microphone", started.elapsed().as_secs_f64());
                }
                let end = (spoken + 960).min(speech.len());
                let chunk = speech[spoken..end].to_vec();
                spoken = end;
                chunk
            } else {
                vec![0; 960]
            };
            if microphone.send(EngineInput::Audio(chunk)).is_err() {
                break;
            }
        }
    });
    let camera = inputs.clone();
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_millis(500));
        while camera.send(EngineInput::VideoFrame { rgbx: rgbx.clone(), width, height }).is_ok() {
            ticks.tick().await;
        }
    });
    let stopper = inputs.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        let _ = stopper.send(EngineInput::Suspend);
    });
    let end = live_webrtc::run_session(config, &mut queue, &mut on_event).await;
    eprintln!("session ended: {end:?}");
}
