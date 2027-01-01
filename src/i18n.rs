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

// Chinese and Japanese share code points that each draws differently, and the
// fallback picks the shapes by system language instead of the interface's.
const JAPANESE_FONT: &str = if cfg!(windows) {
    "Yu Gothic UI"
} else if cfg!(target_os = "macos") {
    "Hiragino Sans"
} else {
    "Noto Sans CJK JP"
};
const SIMPLIFIED_CHINESE_FONT: &str = if cfg!(windows) {
    "Microsoft YaHei UI"
} else if cfg!(target_os = "macos") {
    "PingFang SC"
} else {
    "Noto Sans CJK SC"
};

/// Every language on offer in dropdown order, English first as the fallback.
pub static LANGUAGES: &[Language] = &[
    Language {
        tag: "en",
        name: "English",
        font: None,
    },
    Language {
        tag: "de",
        name: "Deutsch",
        font: None,
    },
    Language {
        tag: "es",
        name: "Español",
        font: None,
    },
    Language {
        tag: "fr",
        name: "Français",
        font: None,
    },
    Language {
        tag: "pt-BR",
        name: "Português (Brasil)",
        font: None,
    },
    Language {
        tag: "ru",
        name: "Русский",
        font: None,
    },
    Language {
        tag: "ja",
        name: "日本語",
        font: Some(JAPANESE_FONT),
    },
    Language {
        tag: "ko",
        name: "한국어",
        font: None,
    },
    Language {
        tag: "zh-Hans",
        name: "简体中文",
        font: Some(SIMPLIFIED_CHINESE_FONT),
    },
];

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
    use std::collections::{BTreeMap, BTreeSet};

    use fluent_syntax::ast::{Entry, Resource};
    use fluent_syntax::serializer::serialize;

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

    /// Each message in a language's file with the variables it uses.
    fn messages(tag: &str) -> BTreeMap<String, BTreeSet<String>> {
        let file = Assets::get(&format!("{tag}/scryglass.ftl")).unwrap();
        let source = std::str::from_utf8(&file.data).unwrap();
        let parsed = fluent_syntax::parser::parse(source)
            .unwrap_or_else(|(_, errors)| panic!("{tag} does not parse: {errors:?}"));
        let mut messages = BTreeMap::new();
        for entry in parsed.body {
            let Entry::Message(message) = &entry else {
                continue;
            };
            let id = message.id.name.to_string();
            let text = serialize(&Resource { body: vec![entry] });
            let variables = text
                .split('$')
                .skip(1)
                .map(|rest| rest.split([' ', '}', ',', ')']).next().unwrap().to_string())
                .collect();
            let repeated = messages.insert(id.clone(), variables).is_some();
            assert!(!repeated, "{tag} defines {id} twice");
        }
        messages
    }

    #[test]
    fn every_language_has_the_same_messages_and_variables_as_english() {
        let english = messages("en");
        for language in LANGUAGES {
            let tag = language.tag;
            let translated = messages(tag);
            let missing: Vec<_> = english
                .keys()
                .filter(|id| !translated.contains_key(*id))
                .collect();
            assert!(missing.is_empty(), "{tag} is missing {missing:?}");
            for (id, variables) in translated {
                let expected = english
                    .get(&id)
                    .unwrap_or_else(|| panic!("{tag} has {id}, which English does not"));
                assert_eq!(&variables, expected, "variables of {id} in {tag}");
            }
        }
    }

    #[test]
    fn every_translation_file_has_an_entry() {
        let files: BTreeSet<_> = Assets::iter().map(|path| path.to_string()).collect();
        let entries: BTreeSet<_> = LANGUAGES
            .iter()
            .map(|language| format!("{}/scryglass.ftl", language.tag))
            .collect();
        assert_eq!(files, entries);
    }

    #[test]
    fn switching_applies_at_once_and_back_again() {
        set(LanguageChoice::Fixed(Language::from_tag("ja").unwrap()));
        assert_eq!(fl!("menu-file"), "ファイル");
        assert_eq!(font(), iced::Font::with_name(JAPANESE_FONT));
        // The reset on every load has to cover the new language too.
        assert_eq!(
            fl!("dimensions", width = "256", height = "512"),
            "256 × 512 ピクセル"
        );
        set(LanguageChoice::Fixed(&LANGUAGES[0]));
        assert_eq!(fl!("menu-file"), "File");
        assert_eq!(font(), iced::Font::DEFAULT);
    }

    #[test]
    fn counts_take_the_plural_of_their_language() {
        let current = Current::new();
        let items = |tag: &str, count: usize| {
            let index = LANGUAGES.iter().position(|language| language.tag == tag);
            current.load(index.unwrap());
            i18n_embed_fl::fl!(
                current.loader,
                "items",
                count = count,
                number = count.to_string()
            )
        };
        assert_eq!([1, 2].map(|n| items("en", n)), ["1 item", "2 items"]);
        assert_eq!([1, 2].map(|n| items("de", n)), ["1 Element", "2 Elemente"]);
        assert_eq!([0, 2].map(|n| items("fr", n)), ["0 élément", "2 éléments"]);
        assert_eq!([1, 2].map(|n| items("pt-BR", n)), ["1 item", "2 itens"]);
        assert_eq!(
            [1, 2, 5, 11, 21, 22].map(|n| items("ru", n)),
            [
                "1 элемент",
                "2 элемента",
                "5 элементов",
                "11 элементов",
                "21 элемент",
                "22 элемента"
            ]
        );
        assert_eq!(items("ja", 1), "1 項目");
    }

    #[test]
    fn arguments_are_inserted_without_direction_marks() {
        assert_eq!(
            fl!("dimensions", width = "256", height = "512"),
            "256 × 512 pixels"
        );
    }
}
