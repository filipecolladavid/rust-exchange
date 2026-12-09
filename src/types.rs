use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Price(pub u64); // price representation in cents

impl Price {
    pub fn is_zero(self) -> bool {
        self == Price(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Qty(pub u64);

impl Qty {
    pub fn is_zero(self) -> bool {
        self == Qty(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct OrderId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Symbol(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn opposite(self) -> Side {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub id: OrderId,
    pub user: UserId,
    pub side: Side,
    pub price: Price,
    pub qty: Qty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    Place {
        user: UserId,
        side: Side,
        price: Price,
        qty: Qty,
    },
    Cancel {
        user: UserId,
        order_id: OrderId,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelRejectReason {
    UnknownOrder,
    NotOwner,
    AlreadyFilled,
    AlreadyCancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    InvalidQty,
    InvalidPrice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Accepted {
        order_id: OrderId,
        user: UserId,
        side: Side,
        price: Price,
        qty: Qty,
    },

    Trade {
        maker_order: OrderId,
        maker_user: UserId,
        taker_order: OrderId,
        taker_user: UserId,
        price: Price, // the maker's price
        qty: Qty,
    },

    Cancelled {
        order_id: OrderId,
        remaining: Qty,
    },

    CancelRejected {
        order_id: OrderId,
        reason: CancelRejectReason,
    },

    Rejected {
        user: UserId,
        reason: RejectReason,
    },
}

/// The position of a given event in the symbol's stream
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SequencedEvent {
    pub seq: u64,
    pub event: Event,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub symbol: Symbol,
    pub command: Command,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> Command {
        Command::Place {
            user: UserId("random_user".into()),
            side: Side::Buy,
            price: Price(1500),
            qty: Qty(10),
        }
    }

    fn cancel() -> Command {
        Command::Cancel {
            user: UserId("random_user".into()),
            order_id: OrderId(7),
        }
    }

    #[test]
    fn place_round_trips_through_json() {
        let cmd = place();

        let json = serde_json::to_string(&cmd).unwrap();
        let back: Command = serde_json::from_str(&json).unwrap();

        assert_eq!(cmd, back);
    }

    #[test]
    fn cancel_round_trips_through_json() {
        let cmd = cancel();

        let json = serde_json::to_string(&cmd).unwrap();
        let back: Command = serde_json::from_str(&json).unwrap();

        assert_eq!(cmd, back);
    }

    #[test]
    fn place_json_format_is_stable() {
        let json = serde_json::to_string(&place()).unwrap();

        assert_eq!(
            json,
            r#"{"Place":{"user":"random_user","side":"Buy","price":1500,"qty":10}}"#
        );
    }

    #[test]
    fn cancel_json_format_is_stable() {
        let json = serde_json::to_string(&cancel()).unwrap();

        assert_eq!(json, r#"{"Cancel":{"user":"random_user","order_id":7}}"#);
    }
}
