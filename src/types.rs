#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Price(pub u64); // price representation in cents

impl Price {
    pub fn is_zero(self) -> bool {
        self == Price(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Qty(pub u64);

impl Qty {
    pub fn is_zero(self) -> bool {
        self == Qty(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OrderId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UserId(pub String);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Symbol(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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

#[derive(Debug, Clone, PartialEq, Eq)]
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
