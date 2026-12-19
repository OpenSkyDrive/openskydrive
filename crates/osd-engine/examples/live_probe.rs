//! Tries the GPT-Live engine against the service without a microphone: asks by text what is
//! on the screen, answers every `act` call with the given picture and prints what comes back.
//! Silence stands in for the microphone.
//!
//! `OPENAI_API_KEY=... cargo run -p osd-engine --example live_probe -- screen.jpg [seconds]`

use osd_engine::protocol::SessionSettings;
use osd_engine::realtime::{ApiKey, RealtimeConfig};
use osd_engine::{EngineEvent, EngineInput, Language, gpt_live, instructions};
use std::time::Duration;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let picture =
        std::fs::read(args.next().expect("a JPEG picture of the screen")).expect("readable picture");
    let seconds: u64 = args.next().and_then(|text| text.parse().ok()).unwrap_or(40);
    let key = ApiKey::new(&std::env::var("OPENAI_API_KEY").expect("OPENAI_API_KEY"));
    let config = RealtimeConfig {
        api_key: key,
        model: "gpt-live-1.2".to_owned(),
        settings: SessionSettings {
            instructions: instructions::build(1280, 720, false),
            voice: "marin".to_owned(),
            language: Language::English,
        },
        backend_model: gpt_live::DEFAULT_BACKEND_MODEL.to_owned(),
        max_session: None,
    };
    let (inputs, mut queue) = tokio::sync::mpsc::unbounded_channel();
    let feeder = inputs.clone();
    let mut audio_samples = 0_usize;
    let mut spoken = String::new();
    let mut on_event = move |event: EngineEvent| {
        match event {
            EngineEvent::Ready => {
                eprintln!("ready");
                let _ = feeder.send(EngineInput::Text(
                    "Look at the screen and tell me in one sentence what is open.".to_owned(),
                ));
            }
            EngineEvent::Audio(samples) => audio_samples += samples.len(),
            EngineEvent::AssistantText(text) => spoken.push_str(&text),
            EngineEvent::CommandLine { call_id, line } => eprintln!("command {call_id}: {line}"),
            EngineEvent::CallFinished { call_id, is_complete } => {
                eprintln!("call {call_id} finished (complete: {is_complete}); answering with the picture");
                let _ = feeder.send(EngineInput::CallResult {
                    call_id,
                    report: "0 commands ran.".to_owned(),
                    picture: Some(picture.clone()),
                    zoom: None,
                    should_reply: true,
                });
            }
            EngineEvent::ResponseDone { .. } => {
                eprintln!(
                    "reply ended; said: {spoken:?} ({:.1} s of audio)",
                    audio_samples as f64 / 24_000.0
                );
                spoken.clear();
            }
            other => eprintln!("{other:?}"),
        }
        true
    };
    // The service needs a steady stream of input audio, silence included, like a microphone.
    let microphone = inputs.clone();
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(Duration::from_millis(40));
        loop {
            ticks.tick().await;
            if microphone.send(EngineInput::Audio(vec![0; 960])).is_err() {
                break;
            }
        }
    });
    let stopper = inputs.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(seconds)).await;
        let _ = stopper.send(EngineInput::Suspend);
    });
    let end = gpt_live::run_session(config, &mut queue, &mut on_event).await;
    eprintln!("session ended: {end:?}");
}
