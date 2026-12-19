//! The language the assistant listens and speaks in.
//!
//! English and Italian come first; more can be added. A new language needs a variant here,
//! an entry in [`Language::ALL`] and an arm in each `match` below (its ISO 639-1 code, its
//! name in the menu, a default voice and the sentence that tells the model to speak it).
//! The menu, `--language`, the saved choice and the transcription follow from those. A
//! language not written in the Latin script also needs the speech gate in
//! `openskydrive/src/gate.rs` to accept its letters.

/// A language the assistant can speak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Language {
    /// English.
    #[default]
    English,
    /// Italian.
    Italian,
}

impl Language {
    /// Every language, in the order the menu lists them.
    pub const ALL: [Self; 2] = [Self::English, Self::Italian];

    /// The ISO 639-1 code, as the transcription service and the settings file use it.
    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Italian => "it",
        }
    }

    /// The language with this ISO 639-1 code, or the language part of a locale such as
    /// `it_IT` or `it-CH`. Case is ignored.
    pub fn from_code(code: &str) -> Option<Self> {
        let language = code.trim().split(['-', '_']).next()?.to_ascii_lowercase();
        Self::ALL.into_iter().find(|candidate| candidate.code() == language)
    }

    /// The name shown in the menu, in English.
    pub fn name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Italian => "Italian",
        }
    }

    /// The voice used in this language until another is chosen.
    pub fn default_voice(self) -> &'static str {
        match self {
            Self::English => "marin",
            Self::Italian => "alloy",
        }
    }

    /// What the model is told about the language to use.
    pub fn instruction(self) -> &'static str {
        match self {
            Self::English => {
                "Speak English, whatever language the user or the screen uses. The command language stays as documented above."
            }
            Self::Italian => {
                "Speak Italian (italiano), whatever language the screen uses. The user speaks Italian to you. The command language stays as documented above: its keywords are English, but the text you type with `text` and the descriptions you give to `click on`, `find` and the like may be in any language."
            }
        }
    }
}

/// The voices of the realtime model, in the order the menu lists them: the two newest first.
pub const VOICES: [&str; 10] =
    ["marin", "cedar", "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse"];

/// True for a voice of the realtime model.
pub fn is_voice(name: &str) -> bool {
    VOICES.contains(&name)
}

#[cfg(test)]
mod tests {
    use super::{Language, VOICES, is_voice};

    #[test]
    fn every_language_starts_with_a_known_voice() {
        for language in Language::ALL {
            assert!(is_voice(language.default_voice()));
        }
        assert!(!is_voice("nova"));
        assert_eq!(VOICES.len(), 10);
    }

    #[test]
    fn codes_and_locales_name_the_language() {
        assert_eq!(Language::from_code("it"), Some(Language::Italian));
        assert_eq!(Language::from_code("it_IT"), Some(Language::Italian));
        assert_eq!(Language::from_code("EN-us"), Some(Language::English));
        assert_eq!(Language::from_code("fr_FR"), None);
        assert_eq!(Language::from_code(""), None);
    }

    #[test]
    fn every_language_reads_back_from_its_code() {
        for language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), Some(language));
        }
    }
}
