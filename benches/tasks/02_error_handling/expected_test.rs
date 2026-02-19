#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_age() {
        assert_eq!(parse_age("25").unwrap(), 25);
    }

    #[test]
    fn test_valid_age_with_whitespace() {
        assert_eq!(parse_age("  30  ").unwrap(), 30);
    }

    #[test]
    fn test_zero_age() {
        assert_eq!(parse_age("0").unwrap(), 0);
    }

    #[test]
    fn test_max_age() {
        assert_eq!(parse_age("150").unwrap(), 150);
    }

    #[test]
    fn test_empty_input() {
        assert!(matches!(parse_age(""), Err(ParseAgeError::Empty)));
    }

    #[test]
    fn test_whitespace_only() {
        assert!(matches!(parse_age("   "), Err(ParseAgeError::Empty)));
    }

    #[test]
    fn test_invalid_number() {
        assert!(matches!(parse_age("abc"), Err(ParseAgeError::InvalidNumber)));
    }

    #[test]
    fn test_negative_number() {
        assert!(matches!(parse_age("-5"), Err(ParseAgeError::InvalidNumber)));
    }

    #[test]
    fn test_out_of_range() {
        assert!(matches!(parse_age("200"), Err(ParseAgeError::OutOfRange)));
    }

    #[test]
    fn test_error_display() {
        let err = parse_age("").unwrap_err();
        let msg = format!("{}", err);
        assert!(!msg.is_empty());
    }
}
