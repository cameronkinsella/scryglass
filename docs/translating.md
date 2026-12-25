# Translating

The interface text lives in [Fluent](https://projectfluent.org) files, one per
language: `i18n/<tag>/scryglass.ftl`. The tag is a
[BCP 47](https://www.rfc-editor.org/info/bcp47) language tag such as `de`,
`pt-BR`, or `zh-Hans`.

Every language except English was drafted by machine and has not been reviewed by
a native speaker. Corrections are welcome, even for a single word. Open an issue
or a pull request.

## Correcting a translation

Edit the text after the `=`. Leave the name before it alone, and keep anything in
braces, such as `{ $size }`, which the app fills in. You can move it to wherever
it reads best.

`i18n/en/scryglass.ftl` is the reference. Its comments say where a message appears
and what its variables hold.

Menus and panels widen to fit their text, but the settings panel stops at the width
of the smallest window, so keep its labels short.

## Adding a language

1. Copy `i18n/en/scryglass.ftl` to `i18n/<tag>/scryglass.ftl` and translate it.
2. Add an entry to `LANGUAGES` in `src/i18n.rs` with the tag and the language's
   own name for itself. Set `font` only if the default draws the wrong letter
   shapes, as it can for Chinese and Japanese.
3. Run `cargo test`. It fails if a message or variable is missing, unknown, or
   misspelled, or if a menu label doesn't fit on one line.

Languages written right to left need layout work first.

Logs, `config.toml` keys, the installer, and error details from the system stay in
English.
