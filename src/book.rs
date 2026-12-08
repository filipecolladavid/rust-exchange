use std::collections::{BTreeMap, HashMap, VecDeque};

use crate::{
    book,
    types::{
        CancelRejectReason::{self, UnknownOrder},
        Event, Order, OrderId, Price, Qty, RejectReason, Side, UserId,
    },
};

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

pub struct OrderBook {
    bids: BookSide,
    asks: BookSide,
    next_id: u64,
    index: HashMap<OrderId, (Side, Price)>, // for cancel later
}

pub struct TopOfBook {
    pub best_bid: Option<Price>,
    pub best_ask: Option<Price>,
}

impl OrderBook {
    /// BIDS -> Buy
    /// ASK  -> Sell
    pub fn new() -> Self {
        OrderBook {
            bids: BookSide::new(Side::Buy),
            asks: BookSide::new(Side::Sell),
            next_id: 1,
            index: HashMap::new(),
        }
    }

    pub fn top(&self) -> TopOfBook {
        TopOfBook {
            best_bid: self.bids.best_price(),
            best_ask: self.asks.best_price(),
        }
    }

    pub fn place(&mut self, user: UserId, side: Side, price: Price, qty: Qty) -> Vec<Event> {
        if qty.0 == 0 {
            return vec![Event::Rejected {
                user,
                reason: RejectReason::InvalidQty,
            }];
        }

        if price.0 == 0 {
            return vec![Event::Rejected {
                user,
                reason: RejectReason::InvalidPrice,
            }];
        }
        // 1. Add the order to the right side
        let order_id = OrderId(self.next_id);
        self.next_id += 1;

        let mut events = vec![Event::Accepted {
            order_id,
            user: user.clone(),
            side,
            price,
            qty,
        }];

        // 2. Match the orders until its fulfilled
        let mut remaining = qty.0;

        let opposite = match side {
            Side::Buy => &mut self.asks,
            Side::Sell => &mut self.bids,
        };

        while remaining > 0 {
            // Check If there's a stock that fulfills the asking/bidding price
            let Some(best) = opposite.best_price() else {
                break;
            };
            let crosses = match side {
                Side::Buy => best <= price,
                Side::Sell => best >= price,
            };

            if !crosses {
                break;
            }

            // Apply the trade
            let maker = opposite.best_order_mut().expect("best_price was Some");
            let traded = remaining.min(maker.qty.0);

            maker.qty.0 -= traded;
            remaining -= traded;

            // Record the trade
            events.push(Event::Trade {
                maker_order: maker.id,
                maker_user: maker.user.clone(),
                taker_order: order_id,
                taker_user: user.clone(),
                price: maker.price,
                qty: Qty(traded),
            });

            if maker.qty.0 == 0 {
                let filled = opposite.pop_best().expect("front order exists");
                self.index.remove(&filled.id);
            }
        }

        // Could not fill this order completely
        if remaining > 0 {
            let order = Order {
                id: order_id,
                user,
                side,
                price,
                qty: Qty(remaining),
            };
            self.index.insert(order_id, (side, price));
            match side {
                Side::Buy => self.bids.push(order),
                Side::Sell => self.asks.push(order),
            }
        }

        events
    }

    pub fn cancel(&mut self, user: UserId, order_id: OrderId) -> Vec<Event> {
        let &(side, price) = match self.index.get(&order_id) {
            Some(order) => order,
            None => {
                return vec![Event::CancelRejected {
                    order_id,
                    reason: CancelRejectReason::UnknownOrder,
                }];
            }
        };

        let book_side = match side {
            Side::Buy => &mut self.bids,
            Side::Sell => &mut self.asks,
        };

        match book_side.get(price, order_id) {
            Some(order) if order.user != user => {
                return vec![Event::CancelRejected {
                    order_id,
                    reason: CancelRejectReason::NotOwner,
                }];
            }
            Some(_) => {}
            None => {
                return vec![Event::CancelRejected {
                    order_id,
                    reason: CancelRejectReason::UnknownOrder,
                }];
            }
        }

        let order = book_side.remove(price, order_id).expect("checked above");
        self.index.remove(&order_id);

        vec![Event::Cancelled {
            order_id,
            remaining: order.qty,
        }]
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

    /// [`BookSide`] tests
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

    /// [`OrderBook`] tests
    #[test]
    fn buy_empty_book_rests() {
        let mut order_book = OrderBook::new();

        let events = order_book.place(UserId("user_1".into()), Side::Buy, Price(1500), Qty(10));
        assert_eq!(
            events,
            vec![Event::Accepted {
                order_id: OrderId(1),
                user: UserId("user_1".into()),
                side: Side::Buy,
                price: Price(1500),
                qty: Qty(10)
            }]
        );

        assert_eq!(order_book.top().best_bid, Some(Price(1500)));
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn sell_empty_book_rests() {
        let mut order_book = OrderBook::new();

        let events = order_book.place(UserId("user_1".into()), Side::Sell, Price(1500), Qty(10));
        assert_eq!(
            events,
            vec![Event::Accepted {
                order_id: OrderId(1),
                user: UserId("user_1".into()),
                side: Side::Sell,
                price: Price(1500),
                qty: Qty(10)
            }]
        );

        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, Some(Price(1500)));
    }

    #[test]
    fn zero_qty_is_rejected() {
        let mut order_book = OrderBook::new();

        let events = order_book.place(UserId("user_1".into()), Side::Sell, Price(1500), Qty(0));

        assert_eq!(
            events,
            vec![Event::Rejected {
                user: UserId("user_1".into()),
                reason: RejectReason::InvalidQty
            }]
        );

        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn zero_qty_is_rejected_first() {
        let mut order_book = OrderBook::new();

        let events = order_book.place(UserId("user_1".into()), Side::Sell, Price(0), Qty(0));

        assert_eq!(
            events,
            vec![Event::Rejected {
                user: UserId("user_1".into()),
                reason: RejectReason::InvalidQty
            }]
        );

        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn zero_price_is_rejected() {
        let mut order_book = OrderBook::new();

        let events = order_book.place(UserId("user_1".into()), Side::Sell, Price(0), Qty(10));

        assert_eq!(
            events,
            vec![Event::Rejected {
                user: UserId("user_1".into()),
                reason: RejectReason::InvalidPrice
            }]
        );

        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn rejected_orders_do_not_consume_ids() {
        let mut order_book = OrderBook::new();

        let user = UserId("user_1".into());
        let first = order_book.place(user.clone(), Side::Buy, Price(1500), Qty(10));
        order_book.place(user.clone(), Side::Buy, Price(1500), Qty(0));
        let second = order_book.place(user.clone(), Side::Buy, Price(1499), Qty(10));

        assert!(matches!(
            first[0],
            Event::Accepted {
                order_id: OrderId(1),
                ..
            }
        ));
        assert!(matches!(
            second[0],
            Event::Accepted {
                order_id: OrderId(2),
                ..
            }
        ));
    }

    #[test]
    fn buy_crossing_one_ask() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1501), Qty(10));

        assert!(matches!(
            bid_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade {qty, ..}] if qty.0 == 10
        ));

        // Should be clean after the trade
        assert_eq!(order_book.top().best_ask, None);
        assert_eq!(order_book.top().best_bid, None);
    }

    #[test]
    fn partial_fill_sell() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(100));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1501), Qty(10));

        assert!(matches!(
            bid_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade {qty, ..}] if qty.0 == 10
        ));

        // ask book should not be empty after trade
        assert_eq!(order_book.top().best_ask, Some(Price(1500)));
        assert!(matches!(
            order_book.asks.best_order_mut(),
            Some(Order{ qty, ..}) if qty.0 == 90
        ));
        assert_eq!(order_book.top().best_bid, None);
    }

    #[test]
    fn bigger_than_ask_resting_sell() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1501), Qty(100));

        assert!(matches!(
            bid_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade {qty, ..}] if qty.0 == 10
        ));

        // bid book should not be empty after trade
        assert_eq!(order_book.top().best_bid, Some(Price(1501)));
        assert!(matches!(
            order_book.bids.best_order_mut(),
            Some(Order{ qty, ..}) if qty.0 == 90
        ));
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn matching_fifo_at_same_price() {
        let mut order_book = OrderBook::new();
        let ask_user_1 = UserId("user_1".into());
        let ask_user_2 = UserId("user_2".into());
        let bid_user = UserId("user_3".into());

        order_book.place(ask_user_1.clone(), Side::Sell, Price(1500), Qty(10));
        order_book.place(ask_user_2.clone(), Side::Sell, Price(1500), Qty(10));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1501), Qty(10));

        assert!(matches!(
            bid_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade { maker_user, .. }] if *maker_user == ask_user_1.clone()
        ));

        // bid book should be empty after trade
        assert_eq!(order_book.top().best_bid, None);
        assert!(matches!(
            order_book.asks.best_order_mut(),
            Some(Order{ user, ..}) if *user == ask_user_2.clone()
        ));
        assert_eq!(order_book.top().best_ask, Some(Price(1500)));
    }

    #[test]
    fn multiple_level_sweep() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_3".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));
        order_book.place(ask_user.clone(), Side::Sell, Price(1501), Qty(10));
        order_book.place(ask_user.clone(), Side::Sell, Price(1502), Qty(10));
        order_book.place(ask_user.clone(), Side::Sell, Price(1503), Qty(10));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1505), Qty(40));

        assert!(matches!(
            bid_result.as_slice(),
            [
                Event::Accepted { .. },
                Event::Trade { .. },
                Event::Trade { .. },
                Event::Trade { .. },
                Event::Trade { .. },
            ]
        ));

        // Both Books are empty afterwards
        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn no_cross_both_rest() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1501), Qty(10));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(10));

        // Only accepted, nothing traded
        assert!(matches!(bid_result.as_slice(), [Event::Accepted { .. }]));

        // Both orders are resting
        assert_eq!(order_book.top().best_bid, Some(Price(1500)));
        assert_eq!(order_book.top().best_ask, Some(Price(1501)));
    }

    #[test]
    fn limit_price_is_respected() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));
        order_book.place(ask_user.clone(), Side::Sell, Price(1502), Qty(10));
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1501), Qty(15));

        // Only trades with the 1500 ask, 1502 is above the limit
        assert!(matches!(
            bid_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade { price, qty, .. }] if price.0 == 1500 && qty.0 == 10
        ));

        // The leftover rests as a bid at the limit price
        assert_eq!(order_book.top().best_bid, Some(Price(1501)));
        assert!(matches!(
            order_book.bids.best_order_mut(),
            Some(Order{ qty, ..}) if qty.0 == 5
        ));

        // The 1502 ask is untouched
        assert_eq!(order_book.top().best_ask, Some(Price(1502)));
        assert!(matches!(
            order_book.asks.best_order_mut(),
            Some(Order{ qty, ..}) if qty.0 == 10
        ));
    }

    #[test]
    fn sell_crossing_bids() {
        let mut order_book = OrderBook::new();
        let bid_user = UserId("user_1".into());
        let ask_user = UserId("user_2".into());

        order_book.place(bid_user.clone(), Side::Buy, Price(1501), Qty(10));
        let ask_result = order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));

        // The trade happens at the maker's price (the bid), not the seller's
        assert!(matches!(
            ask_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade { price, qty, .. }] if price.0 == 1501 && qty.0 == 10
        ));

        // Both Books are empty afterwards
        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn best_price_beats_early_time() {
        let mut order_book = OrderBook::new();
        let bid_user_1 = UserId("user_1".into());
        let bid_user_2 = UserId("user_2".into());
        let ask_user = UserId("user_3".into());

        // user_1 arrives first but at a worse price
        order_book.place(bid_user_1.clone(), Side::Buy, Price(1499), Qty(10));
        order_book.place(bid_user_2.clone(), Side::Buy, Price(1500), Qty(10));
        let ask_result = order_book.place(ask_user.clone(), Side::Sell, Price(1499), Qty(10));

        // user_2 gets filled first because of the better price
        assert!(matches!(
            ask_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade { maker_user, .. }] if *maker_user == bid_user_2.clone()
        ));

        // user_1 is still waiting
        assert_eq!(order_book.top().best_bid, Some(Price(1499)));
        assert!(matches!(
            order_book.bids.best_order_mut(),
            Some(Order{ user, ..}) if *user == bid_user_1.clone()
        ));
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn cancel_resting_order() {
        let mut order_book = OrderBook::new();
        let bid_user = UserId("user_1".into());

        order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(10));
        let events = order_book.cancel(bid_user.clone(), OrderId(1));

        assert_eq!(
            events,
            vec![Event::Cancelled {
                order_id: OrderId(1),
                remaining: Qty(10)
            }]
        );

        // Nothing left in the book or in the index
        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
        assert!(order_book.index.is_empty());
    }

    #[test]
    fn cancel_after_partial_fill() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(100));
        order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(40));
        let events = order_book.cancel(ask_user.clone(), OrderId(1));

        // Only what is still resting gets cancelled, the 40 already traded
        assert_eq!(
            events,
            vec![Event::Cancelled {
                order_id: OrderId(1),
                remaining: Qty(60)
            }]
        );

        assert_eq!(order_book.top().best_ask, None);
        assert_eq!(order_book.top().best_bid, None);
    }

    #[test]
    fn cancel_middle_of_queue() {
        let mut order_book = OrderBook::new();
        let ask_user_1 = UserId("user_1".into());
        let ask_user_2 = UserId("user_2".into());
        let ask_user_3 = UserId("user_3".into());
        let bid_user = UserId("user_4".into());

        order_book.place(ask_user_1.clone(), Side::Sell, Price(1500), Qty(10));
        order_book.place(ask_user_2.clone(), Side::Sell, Price(1500), Qty(10));
        order_book.place(ask_user_3.clone(), Side::Sell, Price(1500), Qty(10));

        let events = order_book.cancel(ask_user_2.clone(), OrderId(2));
        assert!(matches!(
            events.as_slice(),
            [Event::Cancelled { order_id: OrderId(2), .. }]
        ));

        // The other two keep their arrival order
        let bid_result = order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(20));
        assert!(matches!(
            bid_result.as_slice(),
            [
                Event::Accepted { .. },
                Event::Trade { maker_order: first, .. },
                Event::Trade { maker_order: second, .. },
            ] if *first == OrderId(1) && *second == OrderId(3)
        ));

        // Both Books are empty afterwards
        assert_eq!(order_book.top().best_bid, None);
        assert_eq!(order_book.top().best_ask, None);
    }

    #[test]
    fn cancel_unknown_order() {
        let mut order_book = OrderBook::new();

        let events = order_book.cancel(UserId("user_1".into()), OrderId(99));

        assert_eq!(
            events,
            vec![Event::CancelRejected {
                order_id: OrderId(99),
                reason: CancelRejectReason::UnknownOrder
            }]
        );
    }

    #[test]
    fn cancel_wrong_user_keeps_order() {
        let mut order_book = OrderBook::new();
        let bid_user = UserId("user_1".into());
        let other_user = UserId("user_2".into());
        let ask_user = UserId("user_3".into());

        order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(10));
        let events = order_book.cancel(other_user.clone(), OrderId(1));

        assert_eq!(
            events,
            vec![Event::CancelRejected {
                order_id: OrderId(1),
                reason: CancelRejectReason::NotOwner
            }]
        );

        // The order is still resting
        assert_eq!(order_book.top().best_bid, Some(Price(1500)));

        // And it can still be matched
        let ask_result = order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));
        assert!(matches!(
            ask_result.as_slice(),
            [Event::Accepted { .. }, Event::Trade { maker_user, .. }] if *maker_user == bid_user.clone()
        ));
        assert_eq!(order_book.top().best_bid, None);
    }

    #[test]
    fn cancel_after_full_fill() {
        let mut order_book = OrderBook::new();
        let ask_user = UserId("user_1".into());
        let bid_user = UserId("user_2".into());

        order_book.place(ask_user.clone(), Side::Sell, Price(1500), Qty(10));
        order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(10));

        // The counter order arrived first, so the cancel is too late
        let events = order_book.cancel(ask_user.clone(), OrderId(1));

        assert_eq!(
            events,
            vec![Event::CancelRejected {
                order_id: OrderId(1),
                reason: CancelRejectReason::UnknownOrder
            }]
        );
    }

    #[test]
    fn double_cancel() {
        let mut order_book = OrderBook::new();
        let bid_user = UserId("user_1".into());

        order_book.place(bid_user.clone(), Side::Buy, Price(1500), Qty(10));
        let first = order_book.cancel(bid_user.clone(), OrderId(1));
        let second = order_book.cancel(bid_user.clone(), OrderId(1));

        assert!(matches!(first.as_slice(), [Event::Cancelled { .. }]));
        assert_eq!(
            second,
            vec![Event::CancelRejected {
                order_id: OrderId(1),
                reason: CancelRejectReason::UnknownOrder
            }]
        );
    }
}
