use std::collections::{BTreeMap, VecDeque};

use crate::types::{Order, OrderId, Price, Side};

pub struct BookSide {
    side: Side,
    levels: BTreeMap<Price, VecDeque<Order>>,
}

impl BookSide {
    pub fn new(side: Side) -> Self {
        BookSide {
            side,
            levels: BTreeMap::new(),
        }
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
        self.levels.entry(order.price).or_default().push_back(order);
    }

    /// Front order at the best level, mutable so matching can reduce its qty
    /// None if doesn't exist
    pub fn best_order_mut(&mut self) -> Option<&mut Order> {
        let price = self.best_price()?;
        self.levels.get_mut(&price)?.front_mut()
    }

    /// Drop the level at `price` if it has no orders left.
    fn drop_if_empty(&mut self, price: Price) {
        if self.levels.get(&price).is_some_and(|q| q.is_empty()) {
            self.levels.remove(&price);
        }
    }

    /// Remove the front order at the best level, and drop the level if it's now empty.
    /// None if empty
    pub fn pop_best(&mut self) -> Option<Order> {
        let price = self.best_price()?;
        let orders = self.levels.get_mut(&price)?;
        let order = orders.pop_front();

        self.drop_if_empty(price);

        order
    }

    /// Remove a specific order from the level at `price`.
    /// None if the level or the order isn't there
    pub fn remove(&mut self, price: Price, id: OrderId) -> Option<Order> {
        let orders = self.levels.get_mut(&price)?;
        let pos = orders.iter().position(|o| o.id == id)?;
        let order = orders.remove(pos);

        self.drop_if_empty(price);

        order
    }

    /// Peek at a specific order without removing it
    pub fn get(&self, price: Price, id: OrderId) -> Option<&Order> {
        self.levels.get(&price)?.iter().find(|o| o.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Qty, UserId};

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
        assert_eq!(side.best_order_mut(), None);
        assert_eq!(side.best_price(), None);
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
        asks.push(order(1, Side::Sell, 3328, 10));
        asks.push(order(2, Side::Sell, 3330, 10));
        asks.push(order(3, Side::Sell, 3329, 10));
        assert_eq!(asks.best_price(), Some(Price(3328)));
    }

    #[test]
    fn same_price_is_fifo() {
        let mut asks = BookSide::new(Side::Sell);

        asks.push(order(1, Side::Sell, 3330, 10));
        asks.push(order(2, Side::Sell, 3330, 10));
        asks.push(order(3, Side::Sell, 3330, 10));

        assert_eq!(asks.pop_best().unwrap().id, OrderId(1));
        assert_eq!(asks.pop_best().unwrap().id, OrderId(2));
        assert_eq!(asks.pop_best().unwrap().id, OrderId(3));
    }

    #[test]
    fn pop_walks_levels_best_first() {
        let mut bids = BookSide::new(Side::Buy);
        bids.push(order(1, Side::Buy, 3328, 10));
        bids.push(order(2, Side::Buy, 3330, 10));
        bids.push(order(3, Side::Buy, 3329, 10));

        let prices: Vec<Price> = std::iter::from_fn(|| bids.pop_best())
            .map(|o| o.price)
            .collect();

        assert_eq!(prices, vec![Price(3330), Price(3329), Price(3328)]);
    }

    #[test]
    fn empty_level_is_removed() {
        let mut bids = BookSide::new(Side::Buy);
        bids.push(order(1, Side::Buy, 3330, 10));
        bids.push(order(2, Side::Buy, 3329, 10));

        bids.pop_best();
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

    #[test]
    fn middle_order_removed() {
        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(1, Side::Sell, 3331, 100));
        asks.push(order(2, Side::Sell, 3331, 100));
        asks.push(order(3, Side::Sell, 3331, 100));

        let removed = asks.remove(Price(3331), OrderId(2));

        assert_eq!(removed.unwrap().id, OrderId(2));

        assert_eq!(asks.pop_best().unwrap().id, OrderId(1));
        assert_eq!(asks.pop_best().unwrap().id, OrderId(3));
        assert_eq!(asks.pop_best(), None);
    }

    #[test]
    fn last_level_order_removed() {
        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(1, Side::Sell, 3331, 100));
        asks.push(order(2, Side::Sell, 3332, 100));

        assert_eq!(asks.levels.len(), 2);

        let removed = asks.remove(Price(3331), OrderId(1));
        assert_eq!(removed.unwrap().id, OrderId(1));

        assert_eq!(asks.levels.len(), 1);
        let other = asks.pop_best().unwrap();
        assert_eq!(other.id, OrderId(2));
        assert_eq!(other.price, Price(3332));
    }

    #[test]
    fn remove_with_wrong_price_does_nothing() {
        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(1, Side::Sell, 3331, 100));

        assert_eq!(asks.remove(Price(3332), OrderId(1)), None);
        assert_eq!(asks.levels.len(), 1);
        assert_eq!(asks.best_price(), Some(Price(3331)));
    }

    #[test]
    fn remove_non_existing_order() {
        let mut asks = BookSide::new(Side::Sell);
        asks.push(order(1, Side::Sell, 3331, 100));

        assert_eq!(asks.remove(Price(3335), OrderId(2)), None);
        assert_eq!(asks.levels.len(), 1);
        assert_eq!(asks.best_price(), Some(Price(3331)));
    }
}
