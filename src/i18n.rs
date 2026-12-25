//! The interface text, in Fluent files under `i18n/` that are built into the
//! executable. English is the fallback for anything a language leaves out.

use std::sync::atomic::{AtomicUsize, Ordering};

use i18n_embed::LanguageLoader;
use i18n_embed::fluent::{FluentLanguageLoader, fluent_language_loader};
use unic_langid::LanguageIdentifier;

use crate::config::LanguageChoice;

#[derive(rust_embed::RustEmbed)]
#[folder = "i18n/"]
struct Assets;

/// An interface language. Adding one takes an entry in [`LANGUAGES`] and a
/// `scryglass.ftl` in the `i18n` folder named after its tag.
#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    /// BCP 47 tag, as saved in the config.
    pub tag: &'static str,
    /// The language's own name for itself, for someone who reads nothing else.
    pub name: &'static str,
    /// The system font to ask for, where the default picks the wrong shapes.
    pub font: Option<&'static str>,
}

/// Every language on offer, English first as the fallback.
pub static LANGUAGES: &[Language] = &[Language {
    tag: "en",
    name: "English",
    font: None,
}];

impl Language {
    /// The language with exactly this tag.
    pub fn from_tag(tag: &str) -> Option<&'static Self> {
        LANGUAGES.iter().find(|language| language.tag == tag)
    }

    fn id(&self) -> LanguageIdentifier {
        self.tag.parse().expect("built-in tags are valid")
    }
}

/// Look up a message in the current language. The build fails on an unknown
/// message or argument.
macro_rules! fl {
    ($id:literal) => {
        i18n_embed_fl::fl!($crate::i18n::loader(), $id)
    };
    ($id:literal, $($args:tt)*) => {
        i18n_embed_fl::fl!($crate::i18n::loader(), $id, $($args)*)
    };
}
pub(crate) use fl;

/// The loaded messages and the index in [`LANGUAGES`] they belong to.
struct Current {
    loader: FluentLanguageLoader,
    language: AtomicUsize,
}

impl Current {
    fn new() -> Self {
        let current = Self {
            loader: fluent_language_loader!(),
            language: AtomicUsize::new(0),
        };
        current.load(0);
        current
    }

    fn load(&self, language: usize) {
        self.loader
            .load_languages(&Assets, &[LANGUAGES[language].id()])
            .expect("every language is built in");
        // Direction marks around arguments would show up in copied text and
        // break lookups, and no language here is written right to left.
        self.loader.set_use_isolating(false);
        self.language.store(language, Ordering::Relaxed);
    }
}

#[cfg(not(test))]
fn current() -> &'static Current {
    static CURRENT: std::sync::LazyLock<Current> = std::sync::LazyLock::new(Current::new);
    &CURRENT
}

/// Per thread in tests, so one that switches language leaves the others alone.
#[cfg(test)]
fn current() -> &'static Current {
    thread_local! {
        static CURRENT: &'static Current = Box::leak(Box::new(Current::new()));
    }
    CURRENT.with(|current| *current)
}

/// The loader behind [`fl!`].
pub(crate) fn loader() -> &'static FluentLanguageLoader {
    &current().loader
}

/// The font for text in the current language.
pub fn font() -> iced::Font {
    let language = current().language.load(Ordering::Relaxed);
    LANGUAGES[language]
        .font
        .map_or(iced::Font::DEFAULT, iced::Font::with_name)
}

/// Switch the interface to `choice`. Every window shows it on its next draw.
pub fn set(choice: LanguageChoice) {
    let language = match choice {
        LanguageChoice::System => {
            let available: Vec<_> = LANGUAGES.iter().map(Language::id).collect();
            best_match(sys_locale::get_locales(), &available).unwrap_or(0)
        }
        LanguageChoice::Fixed(language) => LANGUAGES
            .iter()
            .position(|other| other == language)
            .unwrap_or(0),
    };
    if language != current().language.load(Ordering::Relaxed) {
        current().load(language);
    }
}

/// The index in `available` of the first language in `preferred` it covers.
///
/// The script has to match as well as the language, since a reader of
/// Traditional Chinese is not served by Simplified. A tag without a script
/// gets its likely one, so `zh-HK` counts as Traditional. The same region wins
/// over another, and another region is better than no match.
fn best_match(
    preferred: impl IntoIterator<Item = String>,
    available: &[LanguageIdentifier],
) -> Option<usize> {
    let likely = |id: &LanguageIdentifier| {
        let mut id = id.clone();
        id.maximize();
        id
    };
    let available: Vec<_> = available.iter().map(likely).collect();
    preferred
        .into_iter()
        .filter_map(|tag| tag.parse().ok())
        .find_map(|wanted| {
            let wanted = likely(&wanted);
            let readable = |id: &&LanguageIdentifier| {
                id.language == wanted.language && id.script == wanted.script
            };
            let same_region = available
                .iter()
                .position(|id| readable(&id) && id.region == wanted.region);
            same_region.or_else(|| available.iter().position(|id| readable(&id)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tag picked for a user with these preferred languages.
    fn pick(preferred: &[&str]) -> Option<&'static str> {
        const AVAILABLE: [&str; 6] = ["en", "zh-Hans", "ja", "es", "pt-BR", "ru"];
        let ids = AVAILABLE.map(|tag| tag.parse().unwrap());
        best_match(preferred.iter().map(|tag| tag.to_string()), &ids).map(|i| AVAILABLE[i])
    }

    #[test]
    fn a_region_the_language_is_not_split_by_still_matches() {
        assert_eq!(pick(&["ja-JP"]), Some("ja"));
        assert_eq!(pick(&["es-MX"]), Some("es"));
        assert_eq!(pick(&["en-GB"]), Some("en"));
        // Another region's Portuguese beats falling back to English.
        assert_eq!(pick(&["pt-PT"]), Some("pt-BR"));
    }

    #[test]
    fn simplified_chinese_is_only_for_its_readers() {
        assert_eq!(pick(&["zh-CN"]), Some("zh-Hans"));
        assert_eq!(pick(&["zh-Hans-SG"]), Some("zh-Hans"));
        assert_eq!(pick(&["zh"]), Some("zh-Hans"));
        assert_eq!(pick(&["zh-HK"]), None);
        assert_eq!(pick(&["zh-TW"]), None);
        assert_eq!(pick(&["zh-Hant-CN"]), None);
    }

    #[test]
    fn preferences_are_tried_in_order() {
        assert_eq!(pick(&["zh-TW", "ja-JP", "en-US"]), Some("ja"));
        assert_eq!(pick(&["fi-FI", "ru-RU"]), Some("ru"));
    }

    #[test]
    fn unknown_and_unreadable_tags_match_nothing() {
        assert_eq!(pick(&[]), None);
        assert_eq!(pick(&["C", "", "not a tag", "tlh"]), None);
        assert_eq!(pick(&["C", "ja"]), Some("ja"));
    }

    #[test]
    fn arguments_are_inserted_without_direction_marks() {
        assert_eq!(
            fl!("dimensions", width = "256", height = "512"),
            "256 × 512 pixels"
        );
    }
}
