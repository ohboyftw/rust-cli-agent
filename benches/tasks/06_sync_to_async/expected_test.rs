#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[tokio::test]
    async fn test_fetch_all_success() {
        let (user, order, inv) = fetch_all(1, 101, "widget").await;
        assert_eq!(user.unwrap(), "Alice");
        assert!((order.unwrap() - 59.99).abs() < f64::EPSILON);
        assert_eq!(inv.unwrap(), 42);
    }

    #[tokio::test]
    async fn test_fetch_all_user_not_found() {
        let (user, order, inv) = fetch_all(99, 101, "widget").await;
        assert!(user.is_err());
        assert!(order.is_ok());
        assert!(inv.is_ok());
    }

    #[tokio::test]
    async fn test_fetch_all_order_not_found() {
        let (user, order, inv) = fetch_all(1, 999, "widget").await;
        assert!(user.is_ok());
        assert!(order.is_err());
        assert!(inv.is_ok());
    }

    #[tokio::test]
    async fn test_fetch_all_inventory_not_found() {
        let (user, order, inv) = fetch_all(1, 101, "unknown").await;
        assert!(user.is_ok());
        assert!(order.is_ok());
        assert!(inv.is_err());
    }

    #[tokio::test]
    async fn test_concurrent_execution() {
        // All three fetches sleep 100ms each. If concurrent, total < 250ms.
        // If sequential, total >= 300ms.
        let start = Instant::now();
        let _ = fetch_all(1, 101, "widget").await;
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_millis(250),
            "fetch_all took {:?}, expected < 250ms (should be concurrent)",
            elapsed
        );
    }

    #[tokio::test]
    async fn test_individual_fetch_user() {
        assert_eq!(fetch_user(2).await.unwrap(), "Bob");
    }

    #[tokio::test]
    async fn test_individual_fetch_order() {
        assert!((fetch_order(102).await.unwrap() - 120.00).abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn test_individual_fetch_inventory() {
        assert_eq!(fetch_inventory("gadget").await.unwrap(), 7);
    }
}
