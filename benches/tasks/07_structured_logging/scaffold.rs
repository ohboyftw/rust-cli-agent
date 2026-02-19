use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct Order {
    pub id: u32,
    pub customer: String,
    pub total: f64,
    pub processed: bool,
}

pub struct OrderService {
    orders: HashMap<u32, Order>,
    next_id: u32,
}

impl OrderService {
    pub fn new() -> Self {
        Self {
            orders: HashMap::new(),
            next_id: 1,
        }
    }

    /// Create a new order. Should log an info event with order id and customer.
    /// Should log a warning if total is zero.
    // TODO: Add #[instrument(skip(self))] and tracing::info!/warn! calls
    pub fn create_order(&mut self, customer: &str, total: f64) -> Result<u32, String> {
        if customer.is_empty() {
            return Err("customer name cannot be empty".to_string());
        }
        if total < 0.0 {
            return Err("total cannot be negative".to_string());
        }

        let id = self.next_id;
        self.next_id += 1;

        let order = Order {
            id,
            customer: customer.to_string(),
            total,
            processed: false,
        };
        self.orders.insert(id, order);
        Ok(id)
    }

    /// Process an order by id. Should log info on success, error if not found.
    // TODO: Add #[instrument(skip(self))] and tracing::info!/error! calls
    pub fn process_order(&mut self, id: u32) -> Result<(), String> {
        match self.orders.get_mut(&id) {
            Some(order) => {
                order.processed = true;
                Ok(())
            }
            None => Err(format!("order {} not found", id)),
        }
    }

    /// Look up an order. Should log a warning if not found.
    // TODO: Add #[instrument(skip(self))] and tracing::warn! if not found
    pub fn get_order(&self, id: u32) -> Option<&Order> {
        self.orders.get(&id)
    }
}
