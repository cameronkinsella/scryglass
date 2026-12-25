//! The interface text, in Fluent files under `i18n/` that are built into the
//! executable. English is the fallback for anything a language leaves out.

use i18n_embed::LanguageLoader;
use i18n_embed::fluent::{FluentLanguageLoader, fluent_language_loader};

#[derive(rust_embed::RustEmbed)]
#[folder = "i18n/"]
struct Assets;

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

fn new_loader() -> FluentLanguageLoader {
    let loader = fluent_language_loader!();
    loader
        .load_fallback_language(&Assets)
        .expect("English is built in");
    // Direction marks around arguments would show up in copied text and break
    // lookups, and no language here is written right to left.
    loader.set_use_isolating(false);
    loader
}

/// The loader holding the current language.
#[cfg(not(test))]
pub(crate) fn loader() -> &'static FluentLanguageLoader {
    static LOADER: std::sync::LazyLock<FluentLanguageLoader> = std::sync::LazyLock::new(new_loader);
    &LOADER
}

/// Per thread in tests, so one that switches language leaves the others alone.
#[cfg(test)]
pub(crate) fn loader() -> &'static FluentLanguageLoader {
    thread_local! {
        static LOADER: &'static FluentLanguageLoader = Box::leak(Box::new(new_loader()));
    }
    LOADER.with(|loader| *loader)
}

#[cfg(test)]
mod tests {
    #[test]
    fn arguments_are_inserted_without_direction_marks() {
        assert_eq!(
            fl!("dimensions", width = "256", height = "512"),
            "256 × 512 pixels"
        );
    }
}
