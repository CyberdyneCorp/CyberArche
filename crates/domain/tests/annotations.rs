//! Anchors of annotations: limits, and finding the selected text again.
#![allow(clippy::unwrap_used)]

use cyberarche_domain::DomainError;
use cyberarche_domain::annotations::{Anchor, MAX_NOTE_BYTES, MAX_QUOTE_CHARS, valid_note};

/// Without surroundings.
fn anchor(start: usize, quote: &str) -> Anchor {
    Anchor {
        block_id: "b1".into(),
        start,
        end: start + quote.chars().count(),
        quote: quote.into(),
        prefix: String::new(),
        suffix: String::new(),
    }
}

/// The offset in code points of the `nth` occurrence of `quote`.
fn offset(text: &str, quote: &str, nth: usize) -> usize {
    let (byte, _) = text.match_indices(quote).nth(nth).unwrap();
    text[..byte].chars().count()
}

fn select(text: &str, quote: &str, nth: usize) -> Anchor {
    let start = offset(text, quote, nth);
    anchor(start, quote).attach(text).unwrap()
}

fn covered(text: &str, anchor: &Anchor) -> String {
    let length = anchor.end - anchor.start;
    text.chars().skip(anchor.start).take(length).collect()
}

#[test]
fn a_quote_at_its_offsets_stays_and_gets_its_surroundings() {
    let attached = anchor(4, "quick").attach("The quick fox").unwrap();
    assert_eq!((attached.start, attached.end), (4, 9));
    assert_eq!(attached.prefix, "The ");
    assert_eq!(attached.suffix, " fox");
}

#[test]
fn surroundings_hold_32_characters() {
    let text = format!("{}word{}", "é".repeat(40), "ü".repeat(40));
    let attached = select(&text, "word", 0);
    assert_eq!(attached.prefix, "é".repeat(32));
    assert_eq!(attached.suffix, "ü".repeat(32));
}

#[test]
fn offsets_are_corrected_when_the_text_has_moved() {
    let text = "Well, the quick fox";
    let attached = anchor(4, "quick").attach(text).unwrap();
    assert_eq!(attached.start, 10);
    assert_eq!(covered(text, &attached), "quick");
}

#[test]
fn surroundings_decide_between_occurrences_then_distance() {
    let selected = select("red cat, blue cat", "cat", 1);
    // Far from the recorded offsets, but after "blue ".
    let text = "blue cat, a much longer sentence, red cat";
    let attached = selected.attach(text).unwrap();
    assert_eq!(attached.start, offset(text, "cat", 0));

    let text = "cat ...... cat";
    assert_eq!(anchor(9, "cat").attach(text).unwrap().start, 11);
    assert_eq!(anchor(2, "cat").attach(text).unwrap().start, 0);
}

/// Regression: another occurrence at the sent offsets was taken without comparing.
#[test]
fn an_occurrence_that_came_to_the_offsets_does_not_win() {
    let selected = select("ab cd ab ef", "ab", 1);
    let text = "123456ab cd ab ef";
    assert_eq!(offset(text, "ab", 0), selected.start);
    let attached = selected.clone().attach(text).unwrap();
    assert_eq!(attached.start, offset(text, "ab", 1));

    // A client that sent no surroundings only knows the offsets.
    let attached = anchor(selected.start, "ab").attach(text).unwrap();
    assert_eq!(attached.start, selected.start);
}

#[test]
fn overlapping_occurrences_are_all_considered() {
    let text = "xaaay";
    let wanted = Anchor {
        suffix: "y".into(),
        ..anchor(9, "aa")
    };
    assert_eq!(wanted.attach(text).unwrap().start, 2);
}

#[test]
fn offsets_count_code_points() {
    let family = "👨\u{200d}👩\u{200d}👧";
    let accented = "e\u{301}te\u{301}";
    let text = format!("🙂 {family} {accented} fim");
    for (quote, start) in [("🙂", 0), (family, 2), (accented, 8), ("fim", 14)] {
        let attached = anchor(start, quote).attach(&text).unwrap();
        assert_eq!(attached.start, start, "{quote}");
        assert_eq!(covered(&text, &attached), quote);
    }
}

/// The composed and the decomposed form are different text.
#[test]
fn text_is_not_normalized() {
    let result = anchor(0, "é").attach("e\u{301}");
    assert!(matches!(result, Err(DomainError::Conflict(_))));
}

#[test]
fn a_missing_quote_is_a_conflict() {
    for (start, text) in [(0, "other"), (0, ""), (90, "short"), (usize::MAX - 9, "x")] {
        let result = anchor(start, "gone").attach(text);
        assert!(matches!(result, Err(DomainError::Conflict(_))), "{text}");
    }
}

#[test]
fn selections_have_limits() {
    let longest = "🙂".repeat(MAX_QUOTE_CHARS);
    assert_eq!(anchor(0, &longest).validate(), Ok(()));
    // As a browser would count without care: two units for the emoji.
    let in_utf16 = Anchor {
        end: 2,
        ..anchor(0, "🙂")
    };
    let backwards = Anchor {
        start: 5,
        end: 2,
        ..anchor(0, "abc")
    };
    let wide = Anchor {
        prefix: "x".repeat(33),
        ..anchor(0, "abc")
    };
    for refused in [
        anchor(0, ""),
        anchor(0, &"x".repeat(MAX_QUOTE_CHARS + 1)),
        anchor(0, "nul\0"),
        in_utf16,
        backwards,
        wide,
    ] {
        let result = refused.validate();
        assert!(matches!(result, Err(DomainError::ValidationFailed(_))));
    }
}

#[test]
fn notes_have_a_limit_in_bytes_and_blank_ones_are_none() {
    let longest = "é".repeat(MAX_NOTE_BYTES / 2);
    assert_eq!(valid_note(Some(longest.clone())), Ok(Some(longest.clone())));
    assert!(valid_note(Some(longest + "x")).is_err());
    assert!(valid_note(Some("a\0b".into())).is_err());
    assert_eq!(valid_note(Some(" \n".into())), Ok(None));
    assert_eq!(valid_note(None), Ok(None));
}
