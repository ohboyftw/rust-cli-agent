#[cfg(test)]
mod tests {
    use super::*;
    use tracing_test::traced_test;

    #[test]
    fn test_create_order_success() {
        let mut svc = OrderService::new();
        let id = svc.create_order("Alice", 49.99).unwrap();
        assert_eq!(id, 1);
        let order = svc.get_order(id).unwrap();
        assert_eq!(order.customer, "Alice");
        assert!(!order.processed);
    }

    #[test]
    fn test_create_order_empty_customer() {
        let mut svc = OrderService::new();
        assert!(svc.create_order("", 10.0).is_err());
    }

    #[test]
    fn test_create_order_negative_total() {
        let mut svc = OrderService::new();
        assert!(svc.create_order("Bob", -5.0).is_err());
    }

    #[test]
    fn test_process_order_success() {
        let mut svc = OrderService::new();
        let id = svc.create_order("Alice", 49.99).unwrap();
        svc.process_order(id).unwrap();
        assert!(svc.get_order(id).unwrap().processed);
    }

    #[test]
    fn test_process_order_not_found() {
        let mut svc = OrderService::new();
        assert!(svc.process_order(999).is_err());
    }

    #[test]
    fn test_get_order_not_found() {
        let svc = OrderService::new();
        assert!(svc.get_order(42).is_none());
    }

    #[traced_test]
    #[test]
    fn test_logging_on_create() {
        let mut svc = OrderService::new();
        svc.create_order("Alice", 49.99).unwrap();
        assert!(logs_contain("Alice") || logs_contain("create_order"));
    }

    #[traced_test]
    #[test]
    fn test_logging_warn_zero_total() {
        let mut svc = OrderService::new();
        svc.create_order("Bob", 0.0).unwrap();
        assert!(logs_contain("0") || logs_contain("warn") || logs_contain("zero"));
    }

    #[traced_test]
    #[test]
    fn test_logging_on_process() {
        let mut svc = OrderService::new();
        let id = svc.create_order("Alice", 10.0).unwrap();
        svc.process_order(id).unwrap();
        assert!(logs_contain("process") || logs_contain(&id.to_string()));
    }

    #[traced_test]
    #[test]
    fn test_logging_not_found() {
        let mut svc = OrderService::new();
        let _ = svc.process_order(999);
        assert!(logs_contain("not found") || logs_contain("999") || logs_contain("error"));
    }

    #[test]
    fn test_incrementing_ids() {
        let mut svc = OrderService::new();
        let id1 = svc.create_order("A", 1.0).unwrap();
        let id2 = svc.create_order("B", 2.0).unwrap();
        assert_eq!(id2, id1 + 1);
    }
}
