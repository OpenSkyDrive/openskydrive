//! Tries the GPT-Live engine against the service without a microphone: sends one typed
//! request, answers every `act` call with the given picture and prints what comes back.
//! Silence stands in for the microphone. A `watch` line is answered with three copies of the
//! picture as its pictures, and a `say` line is passed to the voice model, as the app does.
//!
//! `OPENAI_API_KEY=... cargo run -p osd-engine --example live_probe -- screen.jpg [seconds] [request]`

use osd_engine::protocol::SessionSettings;
use osd_engine::realtime::{ApiKey, RealtimeConfig};
use osd_engine::{EngineEvent, EngineInput, Language, gpt_live, instructions};
use std::time::{Duration, Instant};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut args = std::env::args().skip(1);
    let picture =
        std::fs::read(args.next().expect("a JPEG picture of the screen")).expect("readable picture");
    let seconds: u64 = args.next().and_then(|text| text.parse().ok()).unwrap_or(40);
    let request = args
        .next()
        .unwrap_or_else(|| "Look at the screen and tell me in one sentence what is open.".to_owned());
    let key = ApiKey::new(&std::env::var("OPENAI_API_KEY").expect("OPENAI_API_KEY"));
    let config = RealtimeConfig {
        api_key: key,
        model: "gpt-live-1.2".to_owned(),
        settings: SessionSettings {
            instructions: instructions::build(1280, 720, false),
            voice: "marin".to_owned(),
            language: Language::English,
        },
        backend_model: std::env::var("OSD_BACKEND_MODEL")
            .unwrap_or_else(|_| gpt_live::DEFAULT_BACKEND_MODEL.to_owned()),
        speech_eagerness: String::new(),
        standby_seconds: None,
        max_session: None,
    };
    let (inputs, mut queue) = tokio::sync::mpsc::unbounded_channel();
    let feeder = inputs.clone();
    let started = Instant::now();
    let mut audio_samples = 0_usize;
    let mut spoken = String::new();
    let mut watch_seconds = 0.0_f64;
    let mut on_event = move |event: EngineEvent| {
        let at = started.elapsed().as_secs_f64();
        match event {
            EngineEvent::Ready => {
                eprintln!("{at:5.1} ready; asking: {request}");
                let _ = feeder.send(EngineInput::Text(request.clone()));
            }
            EngineEvent::Audio(samples) => audio_samples += samples.len(),
            EngineEvent::AssistantText(text) => spoken.push_str(&text),
            EngineEvent::CommandLine { call_id: _, line } => {
                eprintln!("{at:5.1} command: {line}");
                if let Some(text) = line.strip_prefix("say ") {
                    let _ = feeder.send(EngineInput::Commentary(text.to_owned()));
                } else if let Some(length) = line.strip_prefix("watch ") {
                    watch_seconds = length.trim().parse().unwrap_or(0.0);
                }
            }
            EngineEvent::CallFinished { call_id, is_complete } => {
                let (report, frames) = if watch_seconds > 0.0 {
                    let report = format!(
                        "Ran. Watched the screen for {watch_seconds:.1} s: 3 pictures, taken at 0.0 s, 2.0 s, 4.0 s, come before the picture of the screen now, oldest first."
                    );
                    (report, vec![picture.clone(), picture.clone(), picture.clone()])
                } else {
                    ("Ran.".to_owned(), Vec::new())
                };
                eprintln!(
                    "{at:5.1} call finished (complete: {is_complete}); answering with {} watch pictures",
                    frames.len()
                );
                watch_seconds = 0.0;
                let _ = feeder.send(EngineInput::CallResult {
                    call_id,
                    report,
                    picture: Some(picture.clone()),
                    zoom: None,
                    frames,
                    should_reply: true,
                });
            }
            EngineEvent::ResponseDone { .. } => {
                if !spoken.trim().is_empty() {
                    eprintln!(
                        "{at:5.1} said: {spoken:?} ({:.1} s of audio so far)",
                        audio_samples as f64 / 24_000.0
                    );
                }
                spoken.clear();
            }
            EngineEvent::ResponseStarted { .. } | EngineEvent::PersonSpoke => {}
            other => eprintln!("{at:5.1} {other:?}"),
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
