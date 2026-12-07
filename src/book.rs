use std::collections::{BTreeMap, VecDeque};

use crate::types::{Order, Price, Side};

pub struct BookSide {
    side: Side,
    levels: BTreeMap<Price, VecDeque<Order>>,
}

impl BookSide {
    pub fn new(side: Side) -> Self {
        BookSide { side, levels: BTreeMap::new() }
    }

    /// Returns the best price for this Book, None if empty
    pub fn best_price(&self) -> Option<Price> {
        match self.side {
            Side::Buy => self.levels.keys().next_back().copied(),
            Side::Sell => self.levels.keys().next().copied(),
        }
    }

    /// Pushes a new order into the Book
    pub fn push(&mut self, order: Order) {
        self.levels
            .entry(order.price)
            .or_default()
            .push_back(order);
    }

    /// Front order at the best level, mutable so matching can reduce its qty
    /// None if doesn't exist
    pub fn best_order_mut(&mut self) -> Option<&mut Order> {
        let price = self.best_price()?;
        self.levels.get_mut(&price)?.front_mut()
    }

    /// Remove the front order at the best level, and drop the level if it's now empty.
    /// None if empty
    pub fn pop_best(&mut self) -> Option<Order> {
        let price = self.best_price()?;
        let orders = self.levels.get_mut(&price)?;
        let order = orders.pop_front();
        if orders.is_empty() {
            self.levels.remove(&price);
        }
        order
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{OrderId, Qty, UserId};

    fn order(id: u64, side: Side, price: u64, qty: u64) -> Order {
        Order {
            id: OrderId(id),
            user: UserId(format!("user_{id}")),
            side,
            price: Price(price),
            qty: Qty(qty),
        }
    }

    #[test]
    fn empty_side_has_no_best() {
        let mut side = BookSide::new(Side::Buy);
        assert_eq!(side.best_price(), None);
        assert_eq!(side.best_order_mut(), None);
        assert_eq!(side.pop_best(), None);
    }

    #[test]
    fn bids_best_price_is_highest() {
        let mut bids = BookSide::new(Side::Buy);
        bids.push(order(1, Side::Buy, 3328, 10));
        bids.push(order(2, Side::Buy, 3330, 10));
        bids.push(order(3, Side::Buy, 3329, 10));
        assert_eq!(bids.best_price(), Some(Price(3330)));
    }

    #[test]
    fn asks_best_price_is_lowest() {
        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(1, Side::Sell, 3332, 10));
        asks.push(order(2, Side::Sell, 3331, 10));
        asks.push(order(3, Side::Sell, 3333, 10));
        assert_eq!(asks.best_price(), Some(Price(3331)));
    }

    #[test]
    fn same_price_is_fifo() {
        let mut bids = BookSide::new(Side::Buy);
        bids.push(order(1, Side::Buy, 3330, 10));
        bids.push(order(2, Side::Buy, 3330, 20));
        bids.push(order(3, Side::Buy, 3330, 30));

        assert_eq!(bids.pop_best().unwrap().id, OrderId(1));
        assert_eq!(bids.pop_best().unwrap().id, OrderId(2));
        assert_eq!(bids.pop_best().unwrap().id, OrderId(3));
    }

    #[test]
    fn pop_walks_levels_best_first() {
        let mut bids = BookSide::new(Side::Buy);
        bids.push(order(1, Side::Buy, 3329, 10));
        bids.push(order(2, Side::Buy, 3330, 10));
        bids.push(order(3, Side::Buy, 3328, 10));

        let prices: Vec<Price> = std::iter::from_fn(|| bids.pop_best())
            .map(|o| o.price)
            .collect();
        assert_eq!(prices, vec![Price(3330), Price(3329), Price(3328)]);

        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(4, Side::Sell, 3332, 10));
        asks.push(order(5, Side::Sell, 3331, 10));

        let prices: Vec<Price> = std::iter::from_fn(|| asks.pop_best())
            .map(|o| o.price)
            .collect();
        assert_eq!(prices, vec![Price(3331), Price(3332)]);
    }

    #[test]
    fn empty_level_is_removed() {
        let mut bids = BookSide::new(Side::Buy);
        bids.push(order(1, Side::Buy, 3330, 10));
        bids.push(order(2, Side::Buy, 3329, 10));

        bids.pop_best();
        // 3330 is now empty and must be gone, so 3329 becomes best
        assert_eq!(bids.best_price(), Some(Price(3329)));

        bids.pop_best();
        assert_eq!(bids.best_price(), None);
    }

    #[test]
    fn best_order_mut_allows_reducing_qty() {
        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(1, Side::Sell, 3331, 100));

        asks.best_order_mut().unwrap().qty = Qty(40);

        let popped = asks.pop_best().unwrap();
        assert_eq!(popped.qty, Qty(40));
    }
}