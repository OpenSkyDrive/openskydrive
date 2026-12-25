//! The voice the person chose in the menu bar, kept between launches in a small file under
//! `~/Library/Application Support/OpenSkyDrive`. A missing, unreadable or unknown file means
//! [`DEFAULT_VOICE`].

use crate::settings;

/// The file's name inside the app's folder.
const FILE_NAME: &str = "voice";

/// The voice used until another is chosen.
pub const DEFAULT_VOICE: &str = "marin";

/// The voice a file's text names, when it is one of the realtime voices.
pub fn parse(text: &str) -> Option<String> {
    let voice = text.trim();
    osd_engine::protocol::is_voice(voice).then(|| voice.to_owned())
}

/// The file's text for `voice`.
pub fn format(voice: &str) -> String {
    format!("{voice}\n")
}

/// The voice saved by an earlier launch, or [`DEFAULT_VOICE`].
pub fn load() -> String {
    settings::read(FILE_NAME).and_then(|text| parse(&text)).unwrap_or_else(|| DEFAULT_VOICE.to_owned())
}

/// [`load`] for the setting file at `path`.
#[cfg(test)]
fn load_at(path: &std::path::Path) -> String {
    settings::read_at(path).and_then(|text| parse(&text)).unwrap_or_else(|| DEFAULT_VOICE.to_owned())
}

/// Saves the voice `current` gives for the next launch. `current` is read while saves are
/// held, so the file always ends with the latest voice even when two saves meet.
///
/// # Errors
/// Returns an error when the home folder is unknown or the file cannot be written.
pub fn save(current: impl FnOnce() -> String) -> std::io::Result<()> {
    settings::write_current(FILE_NAME, || format(&current()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use osd_engine::protocol::VOICES;

    #[test]
    fn each_voice_reads_back_as_itself() {
        for voice in VOICES {
            assert_eq!(parse(&format(voice)).as_deref(), Some(voice));
        }
        assert_eq!(format("cedar"), "cedar\n");
    }

    #[test]
    fn only_a_known_voice_is_read_back() {
        assert_eq!(parse("  cedar \r\n").as_deref(), Some("cedar"));
        for text in ["", "\n", "nobody", "Marin", "marin cedar", "\u{0}"] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn saved_voices_load_back_and_anything_else_means_the_default() {
        let home = crate::settings::tests::TempHome::new("voice");
        let file = home.0.join("OpenSkyDrive").join(FILE_NAME);
        assert_eq!(load_at(&file), DEFAULT_VOICE, "a missing file means the default");
        for voice in ["cedar", "alloy"] {
            settings::write_at(&file, &format(voice)).expect("saved");
            assert_eq!(load_at(&file), voice);
        }
        settings::write_at(&file, "nobody\n").expect("saved");
        assert_eq!(load_at(&file), DEFAULT_VOICE);
    }
}
