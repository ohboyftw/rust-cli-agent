#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reverse_hello() {
        assert_eq!(reverse_string("hello"), "olleh");
    }

    #[test]
    fn test_reverse_empty() {
        assert_eq!(reverse_string(""), "");
    }

    #[test]
    fn test_reverse_single_char() {
        assert_eq!(reverse_string("a"), "a");
    }

    #[test]
    fn test_reverse_palindrome() {
        assert_eq!(reverse_string("racecar"), "racecar");
    }

    #[test]
    fn test_reverse_unicode() {
        assert_eq!(reverse_string("cafe\u{0301}"), "\u{0301}efac");
    }

    #[test]
    fn test_reverse_whitespace() {
        assert_eq!(reverse_string("hello world"), "dlrow olleh");
    }
}
