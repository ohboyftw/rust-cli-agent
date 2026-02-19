use std::fmt;
use std::str::FromStr;

#[derive(Debug, PartialEq)]
pub enum Color {
    Red,
    Green,
    Blue,
    Custom(u8, u8, u8),
}

#[derive(Debug, PartialEq)]
pub struct ParseColorError(String);

impl fmt::Display for ParseColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid color: {}", self.0)
    }
}

// TODO: Implement fmt::Display for Color
// - Red   -> "red"
// - Green -> "green"
// - Blue  -> "blue"
// - Custom(r, g, b) -> "#rrggbb" (lowercase hex, zero-padded)

// TODO: Implement FromStr for Color
// - "red"   -> Color::Red   (case-insensitive)
// - "green" -> Color::Green (case-insensitive)
// - "blue"  -> Color::Blue  (case-insensitive)
// - "#ff00aa" -> Color::Custom(255, 0, 170)
// - anything else -> Err(ParseColorError(...))
