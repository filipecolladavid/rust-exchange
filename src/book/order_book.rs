use std::collections::HashMap;

use super::side::BookSide;
use crate::types::{
    CancelRejectReason, Event, Order, OrderId, Price, Qty, RejectReason, Side, UserId,
};

pub struct OrderBook {
    bids: BookSide,
    asks: BookSide,
    next_id: u64,
    index: HashMap<OrderId, (Side, Price)>,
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
mod tests;
