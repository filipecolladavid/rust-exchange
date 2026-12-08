use std::{
    collections::{HashMap, hash_map::Entry},
    sync::mpsc::{Receiver, Sender},
    thread::JoinHandle,
};

use crate::{
    engine::Engine,
    types::{Command, Request, SequencedEvent, Symbol},
};

#[derive(Debug, PartialEq, Eq)]
pub enum RegisterError {
    AlreadyRegistered,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RouteError {
    UnknownSymbol,
    EngineStopped,
}

struct EngineHandle {
    inbox: Sender<Command>,
    events: Receiver<SequencedEvent>,
    thread: JoinHandle<()>,
}

pub struct Gateway {
    engines: HashMap<Symbol, EngineHandle>,
}

impl Gateway {
    pub fn new() -> Self {
        Self {
            engines: HashMap::new(),
        }
    }

    /// Registering a new symbol
    /// Creates a new Engine for a new Symbol
    pub fn register_symbol(&mut self, symbol: Symbol) -> Result<(), RegisterError> {
        match self.engines.entry(symbol.clone()) {
            Entry::Occupied(_) => Err(RegisterError::AlreadyRegistered),
            Entry::Vacant(slot) => {
                let (inbox, events, thread) = Engine::spawn(symbol);
                slot.insert(EngineHandle {
                    inbox,
                    events,
                    thread,
                });
                Ok(())
            }
        }
    }

    pub fn route(&self, request: Request) -> Result<(), RouteError> {
        let engine = self
            .engines
            .get(&request.symbol)
            .ok_or(RouteError::UnknownSymbol)?;

        engine
            .inbox
            .send(request.command)
            .map_err(|_| RouteError::EngineStopped)
    }

    pub fn events(&self, symbol: Symbol) -> Option<&Receiver<SequencedEvent>> {
        self.engines.get(&symbol).map(|h| &h.events)
    }

    pub fn shutdown(self) -> HashMap<Symbol, Vec<SequencedEvent>> {
        let mut remaining = HashMap::new();
        for (symbol, handle) in self.engines {
            let EngineHandle {
                inbox,
                events,
                thread,
            } = handle;

            drop(inbox);
            let _ = thread.join();
            remaining.insert(symbol, events.try_iter().collect());
        }
        remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::
        types::{
            Event::{self},
            OrderId, Price, Qty, Side, UserId,
        }
    ;
    use std::time::Duration;

    fn sym(name: &str) -> Symbol {
        Symbol(name.into())
    }

    fn request(symbol: &str, user: &str, side: Side, price: u64, qty: u64) -> Request {
        Request {
            symbol: sym(symbol),
            command: Command::Place {
                user: UserId(user.into()),
                side,
                price: Price(price),
                qty: Qty(qty),
            },
        }
    }

    fn gateway_with(symbols: &[&str]) -> Gateway {
        let mut gateway = Gateway::new();
        for symbol in symbols {
            gateway.register_symbol(sym(symbol)).unwrap();
        }
        gateway
    }

    fn recv(gateway: &Gateway, symbol: &str, count: usize) -> Vec<SequencedEvent> {
        let events = gateway.events(sym(symbol)).unwrap();
        (0..count)
            .map(|_| events.recv_timeout(Duration::from_secs(2)).unwrap())
            .collect()
    }

    fn seqs(events: &[SequencedEvent]) -> Vec<u64> {
        events.iter().map(|e| e.seq).collect()
    }

    #[test]
    fn routes_to_the_right_engine() {
        let gateway = gateway_with(&["AAPL", "GOOG"]);

        gateway
            .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
            .unwrap();
        let aapl = recv(&gateway, "AAPL", 1);
        assert!(matches!(
            aapl.as_slice(),
            [SequencedEvent {
                event: Event::Accepted { .. },
                ..
            }]
        ));

        gateway
            .route(request("GOOG", "user_1", Side::Buy, 1500, 10))
            .unwrap();
        let goog = recv(&gateway, "GOOG", 1);
        assert_eq!(seqs(&goog), vec![1]);

        gateway.shutdown();
    }

    #[test]
    fn symbols_have_independent_seq() {
        let gateway = gateway_with(&["AAPL", "GOOG"]);

        gateway
            .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
            .unwrap();
        gateway
            .route(request("AAPL", "user_1", Side::Buy, 1499, 10))
            .unwrap();
        gateway
            .route(request("GOOG", "user_1", Side::Buy, 1500, 10))
            .unwrap();

        assert_eq!(seqs(&recv(&gateway, "AAPL", 2)), vec![1, 2]);
        assert_eq!(seqs(&recv(&gateway, "GOOG", 1)), vec![1]);

        gateway.shutdown();
    }

    #[test]
    fn same_symbol_keeps_arrival_order() {
        let gateway = gateway_with(&["AAPL"]);

        gateway
            .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
            .unwrap();
        gateway
            .route(request("AAPL", "user_2", Side::Sell, 1500, 10))
            .unwrap();

        let events = recv(&gateway, "AAPL", 3);
        assert_eq!(seqs(&events), vec![1, 2, 3]);

        assert!(matches!(
            events[0].event,
            Event::Accepted { order_id: OrderId(1), ref user, .. } if *user == UserId("user_1".into())
        ));
        assert!(matches!(
            events[1].event,
            Event::Accepted { order_id: OrderId(2), ref user, .. } if *user == UserId("user_2".into())
        ));
        assert!(matches!(
            events[2].event,
            Event::Trade {
                maker_order: OrderId(1),
                taker_order: OrderId(2),
                ..
            }
        ));

        gateway.shutdown();
    }

    #[test]
    fn unknown_symbol_is_rejected() {
        let gateway = gateway_with(&["AAPL", "GOOG"]);
        let result = gateway.route(request("UNKN", "user_1", Side::Buy, 1500, 10));

        assert_eq!(result, Err(RouteError::UnknownSymbol));
        assert!(gateway.events(sym("UNKN")).is_none());

        gateway.shutdown();
    }

    #[test]
    fn registering_twice_is_rejected_and_keeps_the_book() {
        let mut gateway = gateway_with(&["AAPL"]);

        gateway
            .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
            .unwrap();
        assert_eq!(seqs(&recv(&gateway, "AAPL", 1)), vec![1]);

        assert_eq!(
            gateway.register_symbol(sym("AAPL")),
            Err(RegisterError::AlreadyRegistered)
        );

        // A cross ensures that the book survived
        gateway
            .route(request("AAPL", "user_2", Side::Sell, 1500, 10))
            .unwrap();
        let events = recv(&gateway, "AAPL", 2);
        assert_eq!(seqs(&events), vec![2, 3]);
        assert!(matches!(events[1].event, Event::Trade { .. }));

        gateway.shutdown();
    }

    #[test]
    fn shutdown_drains_pending_commands() {
        let gateway = gateway_with(&["AAPL", "GOOG"]);

        for price in 1500..1550 {
            gateway
                .route(request("AAPL", "user_1", Side::Buy, price, 10))
                .unwrap();
            gateway
                .route(request("GOOG", "user_1", Side::Buy, price, 10))
                .unwrap();
        }

        // Not consuming from the ev_rx -> All events are still queued to be consumed
        let remaining = gateway.shutdown();
        assert_eq!(seqs(&remaining[&sym("AAPL")]), (1..=50).collect::<Vec<_>>());
        assert_eq!(seqs(&remaining[&sym("GOOG")]), (1..=50).collect::<Vec<_>>());
    }
}
