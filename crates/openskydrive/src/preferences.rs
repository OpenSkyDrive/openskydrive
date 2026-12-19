//! Choices made in the menu that last from one start to the next.
//!
//! Each is one small text file in `~/Library/Application Support/OpenSkyDrive`.

use osd_engine::Language;
use std::path::{Path, PathBuf};

const LANGUAGE_FILE: &str = "language";
const BACKEND_MODEL_FILE: &str = "backend-model";
const LIVE_VIDEO_FILE: &str = "live-video";

/// The file that holds the voice chosen for `language`.
fn voice_file(language: Language) -> String {
    format!("voice-{}", language.code())
}

/// The folder the files live in, or `None` when the home folder is unknown.
fn directory() -> Option<PathBuf> {
    directory_in(std::env::var_os("HOME").as_deref())
}

fn directory_in(home: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    home.map(Path::new)
        .filter(|home| home.is_absolute())
        .map(|home| home.join("Library/Application Support/OpenSkyDrive"))
}

/// The language to start in: the one last chosen in the menu, else the system's own when it
/// is one the assistant speaks, else English.
pub fn language() -> Language {
    saved_language().or_else(system_language).unwrap_or_default()
}

fn saved_language() -> Option<Language> {
    let text = std::fs::read_to_string(directory()?.join(LANGUAGE_FILE)).ok()?;
    Language::from_code(&text)
}

fn system_language() -> Option<Language> {
    let locale = objc2_foundation::NSLocale::currentLocale().localeIdentifier().to_string();
    Language::from_code(&locale)
}

/// Remembers `language` for the next start.
///
/// # Errors
/// Returns an error when the folder or the file cannot be written.
pub fn save_language(language: Language) -> std::io::Result<()> {
    let directory = directory().ok_or_else(|| std::io::Error::other("the home folder is unknown"))?;
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join(LANGUAGE_FILE), language.code())
}

/// The voice to speak `language` with: the one last chosen for it in the menu, else its default.
pub fn voice(language: Language) -> String {
    directory()
        .and_then(|directory| std::fs::read_to_string(directory.join(voice_file(language))).ok())
        .map(|text| text.trim().to_owned())
        .filter(|voice| osd_engine::language::is_voice(voice))
        .unwrap_or_else(|| language.default_voice().to_owned())
}

/// Remembers `voice` for `language`, for the next start and the next switch to it.
///
/// # Errors
/// Returns an error when the folder or the file cannot be written.
pub fn save_voice(language: Language, voice: &str) -> std::io::Result<()> {
    let directory = directory().ok_or_else(|| std::io::Error::other("the home folder is unknown"))?;
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join(voice_file(language)), voice)
}

/// Whether GPT-Live sees the screen as live video over WebRTC: as last chosen in the menu,
/// else off.
pub fn live_video() -> bool {
    directory()
        .and_then(|directory| std::fs::read_to_string(directory.join(LIVE_VIDEO_FILE)).ok())
        .is_some_and(|text| text.trim() == "on")
}

/// Remembers whether GPT-Live sees the screen as live video.
///
/// # Errors
/// Returns an error when the folder or the file cannot be written.
pub fn save_live_video(is_on: bool) -> std::io::Result<()> {
    let directory = directory().ok_or_else(|| std::io::Error::other("the home folder is unknown"))?;
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join(LIVE_VIDEO_FILE), if is_on { "on" } else { "off" })
}

/// A setting saved as one word, `name` its file: the saved word when it is one of
/// `allowed`, else `default`.
pub fn choice(name: &str, allowed: &[&str], default: &str) -> String {
    directory()
        .and_then(|directory| std::fs::read_to_string(directory.join(name)).ok())
        .map(|text| text.trim().to_owned())
        .filter(|word| allowed.contains(&word.as_str()))
        .unwrap_or_else(|| default.to_owned())
}

/// Remembers a setting saved as one word.
///
/// # Errors
/// Returns an error when the folder or the file cannot be written.
pub fn save_choice(name: &str, word: &str) -> std::io::Result<()> {
    let directory = directory().ok_or_else(|| std::io::Error::other("the home folder is unknown"))?;
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join(name), word)
}

/// The GPT-Live backend, as `MODEL:EFFORT`: the one last chosen in the menu, else the
/// default. A model saved without an effort, by an earlier version, gets the default effort.
pub fn backend_model() -> String {
    use osd_engine::gpt_live::{
        BACKEND_MODELS, DEFAULT_BACKEND_EFFORT, DEFAULT_BACKEND_MODEL, EFFORTS, split_backend,
    };
    directory()
        .and_then(|directory| std::fs::read_to_string(directory.join(BACKEND_MODEL_FILE)).ok())
        .and_then(|text| {
            let (model, effort) = split_backend(&text);
            let is_known =
                BACKEND_MODELS.iter().any(|(known, _)| *known == model) && EFFORTS.contains(&effort);
            is_known.then(|| format!("{model}:{effort}"))
        })
        .unwrap_or_else(|| format!("{DEFAULT_BACKEND_MODEL}:{DEFAULT_BACKEND_EFFORT}"))
}

/// Remembers the GPT-Live backend `model` for the next start.
///
/// # Errors
/// Returns an error when the folder or the file cannot be written.
pub fn save_backend_model(model: &str) -> std::io::Result<()> {
    let directory = directory().ok_or_else(|| std::io::Error::other("the home folder is unknown"))?;
    std::fs::create_dir_all(&directory)?;
    std::fs::write(directory.join(BACKEND_MODEL_FILE), model)
}

#[cfg(test)]
mod tests {
    use super::directory_in;
    use std::path::PathBuf;

    #[test]
    fn the_folder_is_under_application_support() {
        assert_eq!(
            directory_in(Some("/Users/a".as_ref())),
            Some(PathBuf::from("/Users/a/Library/Application Support/OpenSkyDrive"))
        );
        assert_eq!(directory_in(Some("relative".as_ref())), None);
        assert_eq!(directory_in(None), None);
    }
}
