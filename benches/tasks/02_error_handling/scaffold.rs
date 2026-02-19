use std::fmt;

/// Error type for age parsing failures.
/// TODO: Define an enum `ParseAgeError` with variants:
///   - Empty (input was empty)
///   - InvalidNumber (input was not a valid number)
///   - OutOfRange (age was not in 0..=150)
/// Implement `fmt::Display` for it.

/// Parse a string into a valid age (0-150).
/// Currently panics on bad input — refactor to return Result.
pub fn parse_age(input: &str) -> u32 {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        panic!("empty input");
    }
    let age: u32 = trimmed.parse().unwrap();
    if age > 150 {
        panic!("age out of range");
    }
    age
}
