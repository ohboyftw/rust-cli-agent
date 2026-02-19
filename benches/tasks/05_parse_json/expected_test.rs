#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_full_config() {
        let json = r#"{
            "name": "myapp",
            "version": "1.0.0",
            "max_retries": 5,
            "tags": ["prod", "us-east"],
            "database": {
                "host": "localhost",
                "port": 5432
            }
        }"#;
        let config = parse_config(json).unwrap();
        assert_eq!(config.name, "myapp");
        assert_eq!(config.version, "1.0.0");
        assert_eq!(config.max_retries, 5);
        assert_eq!(config.tags, vec!["prod", "us-east"]);
        assert_eq!(config.database.host, "localhost");
        assert_eq!(config.database.port, 5432);
    }

    #[test]
    fn test_default_max_retries() {
        let json = r#"{
            "name": "myapp",
            "version": "0.1.0",
            "database": { "host": "db.example.com", "port": 3306 }
        }"#;
        let config = parse_config(json).unwrap();
        assert_eq!(config.max_retries, 3);
    }

    #[test]
    fn test_default_tags() {
        let json = r#"{
            "name": "myapp",
            "version": "0.1.0",
            "database": { "host": "localhost", "port": 5432 }
        }"#;
        let config = parse_config(json).unwrap();
        assert!(config.tags.is_empty());
    }

    #[test]
    fn test_missing_required_field() {
        let json = r#"{ "name": "myapp" }"#;
        assert!(parse_config(json).is_err());
    }

    #[test]
    fn test_invalid_json() {
        assert!(parse_config("not json").is_err());
    }

    #[test]
    fn test_wrong_type() {
        let json = r#"{
            "name": "myapp",
            "version": "1.0.0",
            "max_retries": "not a number",
            "database": { "host": "localhost", "port": 5432 }
        }"#;
        assert!(parse_config(json).is_err());
    }
}
