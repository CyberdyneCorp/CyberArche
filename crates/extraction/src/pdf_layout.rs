//! Turns positioned characters into lines, words and paragraphs.

use pdf_extract::{MediaBox, OutputDev, OutputError, Transform};

// Distances between characters, in units of the font size.
const NEW_LINE: f64 = 0.5;
const NEW_PARAGRAPH: f64 = 1.5;
const WORD_GAP: f64 = 0.1;
/// Within one string, a smaller gap is letter spacing.
const SPACED_WORD_GAP: f64 = 0.2;

type ArtBox = (f64, f64, f64, f64);

/// Collects a page's text, with a blank line between paragraphs.
#[derive(Default)]
pub struct TextLayout {
    pub text: String,
    /// Where the previous character ended, and its line.
    previous: Option<(f64, f64)>,
    starts_string: bool,
}

impl TextLayout {
    fn separator(&self, x: f64, y: f64, size: f64) -> &'static str {
        let Some((end, line)) = self.previous else {
            return "";
        };
        let drop = (y - line).abs();
        if self.starts_string && drop > size * NEW_LINE && x < end {
            return if drop > size * NEW_PARAGRAPH {
                "\n\n"
            } else {
                "\n"
            };
        }
        if self.starts_string && drop > size * NEW_PARAGRAPH {
            return "\n";
        }
        let word_gap = if self.starts_string {
            WORD_GAP
        } else {
            SPACED_WORD_GAP
        };
        let is_apart = x > end + size * word_gap;
        if is_apart && !self.text.ends_with(char::is_whitespace) {
            " "
        } else {
            ""
        }
    }
}

impl OutputDev for TextLayout {
    fn begin_page(&mut self, _: u32, _: &MediaBox, _: Option<ArtBox>) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn output_character(
        &mut self,
        position: &Transform,
        width: f64,
        _spacing: f64,
        font_size: f64,
        character: &str,
    ) -> Result<(), OutputError> {
        // The side of a square with the area of the scaled character.
        let scale = (position.m11 + position.m21) * (position.m12 + position.m22);
        let size = font_size * scale.abs().sqrt();
        let (x, y) = (position.m31, position.m32);
        let separator = match character.trim() {
            // A space must not be preceded by another.
            "" if self.starts_string => self.separator(x, y, size).trim_start_matches(' '),
            "" => "",
            _ => self.separator(x, y, size),
        };
        self.text.push_str(separator);
        self.text.push_str(character);
        self.previous = Some((x + width * size, y));
        self.starts_string = false;
        Ok(())
    }

    fn begin_word(&mut self) -> Result<(), OutputError> {
        self.starts_string = true;
        Ok(())
    }

    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}
