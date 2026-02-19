#[cfg(test)]
mod tests {
    use super::*;

    // Display tests
    #[test]
    fn test_display_red() {
        assert_eq!(format!("{}", Color::Red), "red");
    }

    #[test]
    fn test_display_green() {
        assert_eq!(format!("{}", Color::Green), "green");
    }

    #[test]
    fn test_display_blue() {
        assert_eq!(format!("{}", Color::Blue), "blue");
    }

    #[test]
    fn test_display_custom() {
        assert_eq!(format!("{}", Color::Custom(255, 0, 170)), "#ff00aa");
    }

    #[test]
    fn test_display_custom_zero() {
        assert_eq!(format!("{}", Color::Custom(0, 0, 0)), "#000000");
    }

    // FromStr tests
    #[test]
    fn test_parse_red() {
        assert_eq!("red".parse::<Color>().unwrap(), Color::Red);
    }

    #[test]
    fn test_parse_case_insensitive() {
        assert_eq!("RED".parse::<Color>().unwrap(), Color::Red);
        assert_eq!("Green".parse::<Color>().unwrap(), Color::Green);
        assert_eq!("BLUE".parse::<Color>().unwrap(), Color::Blue);
    }

    #[test]
    fn test_parse_hex() {
        assert_eq!("#ff00aa".parse::<Color>().unwrap(), Color::Custom(255, 0, 170));
    }

    #[test]
    fn test_parse_hex_uppercase() {
        assert_eq!("#FF00AA".parse::<Color>().unwrap(), Color::Custom(255, 0, 170));
    }

    #[test]
    fn test_parse_invalid() {
        assert!("yellow".parse::<Color>().is_err());
    }

    #[test]
    fn test_parse_invalid_hex() {
        assert!("#zzzzzz".parse::<Color>().is_err());
    }

    #[test]
    fn test_roundtrip() {
        let colors = vec![Color::Red, Color::Green, Color::Blue, Color::Custom(1, 128, 255)];
        for color in colors {
            let s = format!("{}", color);
            let parsed: Color = s.parse().unwrap();
            assert_eq!(parsed, color);
        }
    }
}
