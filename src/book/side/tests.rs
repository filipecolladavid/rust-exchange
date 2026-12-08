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
