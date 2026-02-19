use std::time::Duration;

/// Simulates fetching a user name. Currently blocking.
fn fetch_user(id: u32) -> Result<String, String> {
    std::thread::sleep(Duration::from_millis(100));
    match id {
        1 => Ok("Alice".to_string()),
        2 => Ok("Bob".to_string()),
        _ => Err(format!("user {} not found", id)),
    }
}

/// Simulates fetching an order total. Currently blocking.
fn fetch_order(order_id: u32) -> Result<f64, String> {
    std::thread::sleep(Duration::from_millis(100));
    match order_id {
        101 => Ok(59.99),
        102 => Ok(120.00),
        _ => Err(format!("order {} not found", order_id)),
    }
}

/// Simulates fetching inventory count. Currently blocking.
fn fetch_inventory(item: &str) -> Result<u32, String> {
    std::thread::sleep(Duration::from_millis(100));
    match item {
        "widget" => Ok(42),
        "gadget" => Ok(7),
        _ => Err(format!("item '{}' not found", item)),
    }
}

/// Fetch user, order, and inventory data.
/// TODO: Refactor to async. Each fetch_* should be an async fn using
/// `tokio::time::sleep` instead of `thread::sleep`.
/// Use `tokio::join!` to run all three concurrently.
pub fn fetch_all(user_id: u32, order_id: u32, item: &str)
    -> (Result<String, String>, Result<f64, String>, Result<u32, String>)
{
    let user = fetch_user(user_id);
    let order = fetch_order(order_id);
    let inventory = fetch_inventory(item);
    (user, order, inventory)
}
