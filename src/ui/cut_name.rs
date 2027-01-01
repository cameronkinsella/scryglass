//! A name on one line, with its middle cut out where it is too long.
//!
//! Three gray dots mark the cut, and the letters beside them fade. An ellipsis
//! could be part of the name itself.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use iced::advanced::text::{self, Paragraph as _};
use iced::widget::text::{Rich, Span, Wrapping};
use iced::{Element, Font, Length, Theme};
use unicode_segmentation::UnicodeSegmentation;

use super::{font, text_width, theme};

const MARK: &str = " ••• ";
/// The size of the mark relative to the text, which puts its dots at about the
/// middle of the lowercase letters.
const MARK_SCALE: f32 = 0.85;
/// The opacity of the letters beside the cut, from the closest one outwards.
const FADE: [f32; 3] = [0.4, 0.6, 0.8];

/// Far more names than are on screen at once.
const REMEMBERED: usize = 1000;

/// A name, its size and the width of its place, both as bits, and the font.
type Key = (String, u32, u32, Font);

thread_local! {
    /// Measuring takes far longer than the rest of a redraw, and most redraws
    /// show the same names.
    static CUTS: RefCell<HashMap<Key, Option<Range<usize>>>> = RefCell::default();
}

/// A name for a place of a certain width.
#[derive(Debug)]
pub struct CutName {
    name: String,
    size: f32,
    /// The part that is left out.
    cut: Option<Range<usize>>,
}

impl CutName {
    /// `name` with as much of its start and end as fits in `width` at this text
    /// `size`. In less than the width of the mark, only the mark is left.
    pub fn new(name: String, size: f32, width: f32) -> Self {
        let key = (name, size.to_bits(), width.to_bits(), font());
        let cut = CUTS.with_borrow_mut(|known| {
            if let Some(cut) = known.get(&key) {
                return cut.clone();
            }
            if known.len() == REMEMBERED {
                known.clear();
            }
            let cut = cut_to_fit(&key.0, size, width);
            known.insert(key.clone(), cut.clone());
            cut
        });
        Self {
            name: key.0,
            size,
            cut,
        }
    }

    pub fn view<'a, M: 'a>(&self, theme: &Theme, width: impl Into<Length>) -> Element<'a, M> {
        match &self.cut {
            Some(cut) => Rich::<(), M>::with_spans(self.spans(cut, theme))
                .size(self.size)
                .font(font())
                .wrapping(Wrapping::None)
                .width(width)
                .into(),
            None => super::text(self.name.clone())
                .size(self.size)
                .wrapping(Wrapping::None)
                .width(width)
                .into(),
        }
    }

    fn spans(&self, cut: &Range<usize>, theme: &Theme) -> Vec<Span<'static>> {
        let (start, end) = (&self.name[..cut.start], &self.name[cut.end..]);
        let faded = |part: &str, opacity| plain(part).color(theme::faded_text(theme, opacity));

        // Each letter fades together with any space after it.
        let mut before: Vec<_> = letters(start).rev().take(FADE.len()).collect();
        before.reverse();
        before.push(start.len());
        let steps = before.windows(2).zip(FADE[..before.len() - 1].iter().rev());
        let fading_out = steps.map(|(at, opacity)| faded(&start[at[0]..at[1]], *opacity));

        let after = letters(end).chain([end.len()]).take(FADE.len() + 1);
        let after: Vec<_> = after.collect();
        let steps = after.windows(2).zip(FADE);
        let fading_in = steps.map(|(at, opacity)| faded(&end[at[0]..at[1]], opacity));

        [plain(&start[..before[0]])]
            .into_iter()
            .chain(fading_out)
            .chain([mark(self.size).color(theme::tokens(theme).text_secondary)])
            .chain(fading_in)
            .chain([plain(&end[after[after.len() - 1]..])])
            .collect()
    }
}

/// For what goes by whether or how much a name was cut.
#[cfg(any(test, feature = "folder-panel"))]
impl CutName {
    /// The whole name.
    pub fn full(&self) -> &str {
        &self.name
    }

    pub fn is_cut(&self) -> bool {
        self.cut.is_some()
    }

    /// How wide it is drawn.
    pub fn width(&self) -> f32 {
        match &self.cut {
            Some(cut) => cut_width(&self.name, cut, self.size),
            None => text_width(&self.name, self.size),
        }
    }
}

/// The part to leave out of `name`, if it is wider than `width`.
fn cut_to_fit(name: &str, size: f32, width: f32) -> Option<Range<usize>> {
    #[cfg(test)]
    tests::MEASUREMENTS.set(tests::MEASUREMENTS.get() + 1);

    if text_width(name, size) <= width {
        return None;
    }
    // What looks like one letter can be several characters.
    let letters = name.grapheme_indices(true).map(|(at, _)| at);
    let letters: Vec<usize> = letters.chain([name.len()]).collect();
    let count = letters.len() - 1;
    let keeping = |kept: usize| {
        let start = &name[..letters[kept.div_ceil(2)]];
        let end = &name[letters[count - kept / 2]..];
        // The mark has its own space around it.
        start.trim_end().len()..name.len() - end.trim_start().len()
    };
    let fits = |cut| cut_width(name, &cut, size) <= width;
    let kept: Vec<usize> = (1..count).collect();
    Some(keeping(kept.partition_point(|&kept| fits(keeping(kept)))))
}

/// Where each visible letter starts.
fn letters(part: &str) -> impl DoubleEndedIterator<Item = usize> {
    let letters = part.grapheme_indices(true);
    letters.filter_map(|(at, letter)| (!letter.trim().is_empty()).then_some(at))
}

fn plain(content: &str) -> Span<'static> {
    Span::new(content.to_owned())
}

fn mark(size: f32) -> Span<'static> {
    plain(MARK).size(size * MARK_SCALE)
}

fn cut_width(name: &str, cut: &Range<usize>, size: f32) -> f32 {
    let (start, end) = (plain(&name[..cut.start]), plain(&name[cut.end..]));
    spans_width(&[start, mark(size), end], size)
}

/// Measured the way [`Rich`] draws them.
fn spans_width(spans: &[Span<'_>], size: f32) -> f32 {
    let paragraph = <iced::Renderer as text::Renderer>::Paragraph::with_spans(text::Text {
        content: spans,
        bounds: iced::Size::INFINITE,
        size: size.into(),
        line_height: text::LineHeight::default(),
        font: font(),
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: Wrapping::None,
    });
    paragraph.min_width()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use iced::time::Instant;

    use super::*;
    use crate::app::test_support::draw_at;

    const FAMILY: &str = "👨‍👩‍👧";

    thread_local! {
        pub static MEASUREMENTS: Cell<usize> = const { Cell::new(0) };
    }

    fn themes() -> [Theme; 2] {
        [theme::dark(), theme::light()]
    }

    fn ends(name: &CutName) -> [&str; 2] {
        let cut = name.cut.as_ref().expect("the name is cut");
        [&name.name[..cut.start], &name.name[cut.end..]]
    }

    fn pixels(element: Element<'_, ()>) -> Vec<u8> {
        draw_at(element, Instant::now()).1
    }

    #[test]
    fn a_long_name_keeps_its_ends_and_fits_at_any_size() {
        let names = [
            format!("IMG_{}_0042.jpeg", "holiday".repeat(30)),
            "a long name ".repeat(20) + "end",
            format!("بداية{}نهاية", "كتاب طويل ".repeat(20)),
            format!("始{}終.png", "長い名前".repeat(40)),
            FAMILY.repeat(60),
        ];
        for name in &names {
            for size in [11.0, 13.0, 14.0, 24.0] {
                for width in [90.0, 200.0, 317.0, 600.0] {
                    let cut = CutName::new(name.clone(), size, width);
                    let [start, end] = ends(&cut);
                    assert!(name.starts_with(start) && name.ends_with(end));
                    if width > 12.0 * size {
                        assert!(!start.is_empty() && !end.is_empty(), "{name}");
                    }
                    assert_eq!(cut.full(), name);
                    // As much as fits is kept, to within a wide letter.
                    let spans = cut.spans(cut.cut.as_ref().unwrap(), &theme::dark());
                    let drawn = spans_width(&spans, size);
                    assert!((drawn - cut.width()).abs() < 0.01, "{start} {end}");
                    assert!(drawn <= width, "{start} {end}: {drawn} of {width}");
                    let wasted = width - drawn;
                    assert!(wasted < 6.0 * size, "{start} {end}: {wasted}");
                }
            }
        }
    }

    #[test]
    fn a_name_is_measured_again_only_when_something_changed() {
        use crate::config::LanguageChoice;
        use crate::i18n::{LANGUAGES, set};

        let long = "a long name ".repeat(20);
        let measures = |name: &str, size, width| {
            let before = MEASUREMENTS.get();
            let cut = CutName::new(name.to_owned(), size, width);
            assert_eq!(cut.full(), name);
            assert!(cut.width() <= width);
            MEASUREMENTS.get() > before
        };
        for name in [long.as_str(), "short"] {
            assert!(measures(name, 14.0, 300.0));
            assert!(measures(name, 13.0, 300.0));
            assert!(measures(name, 14.0, 200.0));
            assert!(!measures(name, 14.0, 300.0));
        }
        // Other names on screen don't push it out.
        for row in 0..100 {
            assert!(measures(&format!("{long}{row}"), 14.0, 300.0));
        }
        assert!(!measures(&long, 14.0, 300.0));
        // Another language can have another font.
        let japanese = LANGUAGES.iter().find(|language| language.tag == "ja");
        set(LanguageChoice::Fixed(japanese.unwrap()));
        assert!(measures(&long, 14.0, 300.0));
    }

    #[test]
    fn names_that_differ_only_at_the_end_stay_apart() {
        let [first, second] = ["day 1", "day 2"].map(|end| {
            let name = "a very long name ".repeat(12) + end;
            CutName::new(name, 14.0, 300.0)
        });
        assert!(ends(&first)[1].ends_with("day 1"));
        assert!(ends(&second)[1].ends_with("day 2"));
    }

    #[test]
    fn a_name_that_fits_is_plain_text() {
        let name = CutName::new("iceland … 2024".into(), 14.0, 300.0);
        assert!(!name.is_cut());
        let whole = || crate::ui::text("iceland … 2024").size(14).into();
        for theme in themes() {
            assert!(pixels(name.view(&theme, Length::Shrink)) == pixels(whole()));
        }
    }

    #[test]
    fn letters_fade_towards_gray_dots() {
        for theme in themes() {
            let tokens = theme::tokens(&theme);
            let text = |opacity| {
                Some(iced::Color {
                    a: opacity,
                    ..tokens.text_primary
                })
            };
            let name = CutName {
                name: "Iceland day - in May".into(),
                size: 10.0,
                cut: Some(11..14),
            };
            let spans = name.spans(&(11..14), &theme);
            let spans: Vec<_> = spans.iter().map(|span| (&*span.text, span.color)).collect();
            let expected = [
                ("Iceland ", None),
                ("d", text(0.8)),
                ("a", text(0.6)),
                ("y", text(0.4)),
                (MARK, Some(tokens.text_secondary)),
                ("i", text(0.4)),
                // A space isn't a step of its own.
                ("n ", text(0.6)),
                ("M", text(0.8)),
                ("ay", None),
            ];
            assert_eq!(spans, expected);
        }
    }

    #[test]
    fn a_short_end_fades_what_it_has() {
        let name = CutName {
            name: "ab-c".into(),
            size: 14.0,
            cut: Some(2..3),
        };
        let spans = name.spans(&(2..3), &theme::dark());
        let opacity = |letter| {
            let span = spans.iter().find(|span| span.text == letter).unwrap();
            span.color.unwrap().a
        };
        assert_eq!(["a", "b", "c"].map(opacity), [0.6, 0.4, 0.4]);
    }

    #[test]
    fn what_looks_like_one_letter_stays_whole() {
        for letter in ["e\u{301}", FAMILY, "🇮🇸", "👍🏽", "각"] {
            for width in [80.0, 120.0, 173.0, 240.0] {
                let name = CutName::new(letter.repeat(80), 14.0, width);
                for end in ends(&name) {
                    assert_eq!(end.replace(letter, ""), "", "{end:?}");
                }
                let spans = name.spans(name.cut.as_ref().unwrap(), &theme::dark());
                let faded = spans.iter().filter(|s| s.color.is_some() && s.text != MARK);
                for span in faded {
                    assert_eq!(span.text, letter);
                }
            }
        }
    }

    #[test]
    fn fading_does_not_change_how_letters_join() {
        // Joined Arabic with a ligature, Devanagari and accents of their own.
        for name in ["السلام عليكم", "क्षत्रिय हिन्दी", "cafe\u{301}s", "office fi"]
        {
            let whole = [plain(name)];
            let letters: Vec<_> = name.graphemes(true).map(plain).collect();
            let colored: Vec<_> = letters
                .iter()
                .map(|span| span.clone().color(iced::Color::WHITE))
                .collect();
            assert!(colored.len() > 3);
            let draw = |spans: Vec<Span<'static>>| {
                let text = Rich::<(), ()>::with_spans(spans).size(24.0).font(font());
                pixels(text.color(iced::Color::WHITE).into())
            };
            assert_eq!(spans_width(&whole, 24.0), spans_width(&colored, 24.0));
            assert!(draw(whole.to_vec()) == draw(colored), "{name}");
        }
    }

    #[test]
    fn no_room_leaves_only_the_mark() {
        let name = CutName::new("a long name".into(), 14.0, 0.0);
        assert_eq!(ends(&name), ["", ""]);
        // Nothing to cut doesn't fail either.
        assert_eq!(CutName::new(String::new(), 14.0, 0.0).full(), "");
    }
}
