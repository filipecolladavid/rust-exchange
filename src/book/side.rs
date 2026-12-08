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
mod tests;
