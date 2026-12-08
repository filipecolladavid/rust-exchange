use std::{
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use crate::{
    book::OrderBook,
    types::{Command, SequencedEvent, Symbol},
};

pub struct Engine {
    symbol: Symbol,
    book: OrderBook,
    seq: u64,
}

impl Engine {
    pub fn new(symbol: Symbol) -> Self {
        Engine {
            symbol,
            book: OrderBook::new(),
            seq: 0,
        }
    }

    pub fn handle(&mut self, cmd: Command) -> Vec<SequencedEvent> {
        let events = match cmd {
            Command::Place {
                user,
                side,
                price,
                qty,
            } => self.book.place(user, side, price, qty),
            Command::Cancel { user, order_id } => self.book.cancel(user, order_id),
        };

        events
            .into_iter()
            .map(|event| {
                self.seq += 1;
                SequencedEvent {
                    seq: self.seq,
                    event,
                }
            })
            .collect()
    }

    pub fn run(mut self, inbox: Receiver<Command>, outbox: Sender<SequencedEvent>) {
        for cmd in inbox {
            for event in self.handle(cmd) {
                if outbox.send(event).is_err() {
                    return;
                }
            }
        }
    }

    pub fn spawn(symbol: Symbol) -> (Sender<Command>, Receiver<SequencedEvent>, JoinHandle<()>) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();

        let engine = Engine::new(symbol);
        let handle = thread::spawn(move || engine.run(cmd_rx, ev_tx));

        (cmd_tx, ev_rx, handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Event, OrderId, Price, Qty, Side, UserId};

    fn engine() -> Engine {
        Engine::new(Symbol("AAPL".into()))
    }

    fn place(user: &str, side: Side, price: u64, qty: u64) -> Command {
        Command::Place {
            user: UserId(user.into()),
            side,
            price: Price(price),
            qty: Qty(qty),
        }
    }

    fn cancel(user: &str, order_id: u64) -> Command {
        Command::Cancel {
            user: UserId(user.into()),
            order_id: OrderId(order_id),
        }
    }

    fn seqs(events: &[SequencedEvent]) -> Vec<u64> {
        events.iter().map(|e| e.seq).collect()
    }

    #[test]
    fn seq_is_complete() {
        let mut engine = engine();

        // A resting bid only produces Accepted
        let first = engine.handle(place("user_1", Side::Buy, 1500, 10));
        assert_eq!(seqs(&first), vec![1]);
        assert!(matches!(
            first.as_slice(),
            [SequencedEvent {
                event: Event::Accepted { .. },
                ..
            }]
        ));

        // A crossing sell produces Accepted + Trade
        let second = engine.handle(place("user_2", Side::Sell, 1500, 10));
        assert_eq!(seqs(&second), vec![2, 3]);
        assert!(matches!(
            second.as_slice(),
            [
                SequencedEvent {
                    event: Event::Accepted { .. },
                    ..
                },
                SequencedEvent {
                    event: Event::Trade { .. },
                    ..
                },
            ]
        ));
    }

    #[test]
    fn seq_continues_over_cancel() {
        let mut engine = engine();

        let placed = engine.handle(place("user_1", Side::Buy, 1500, 10));
        assert_eq!(seqs(&placed), vec![1]);

        let cancelled = engine.handle(cancel("user_1", 1));
        assert_eq!(seqs(&cancelled), vec![2]);
        assert!(matches!(
            cancelled.as_slice(),
            [SequencedEvent {
                event: Event::Cancelled { .. },
                ..
            }]
        ));

        // The next command picks up where the cancel left off
        let next = engine.handle(place("user_1", Side::Buy, 1500, 10));
        assert_eq!(seqs(&next), vec![3]);
    }

    #[test]
    fn rejected_command_takes_a_seq() {
        let mut engine = engine();

        let first = engine.handle(place("user_1", Side::Buy, 1500, 10));
        assert_eq!(seqs(&first), vec![1]);

        let rejected = engine.handle(place("user_1", Side::Buy, 1500, 0));
        assert_eq!(seqs(&rejected), vec![2]);
        assert!(matches!(
            rejected.as_slice(),
            [SequencedEvent {
                event: Event::Rejected { .. },
                ..
            }]
        ));

        let rejected_cancel = engine.handle(cancel("user_1", 99));
        assert_eq!(seqs(&rejected_cancel), vec![3]);
        assert!(matches!(
            rejected_cancel.as_slice(),
            [SequencedEvent {
                event: Event::CancelRejected { .. },
                ..
            }]
        ));

        let last = engine.handle(place("user_1", Side::Buy, 1499, 10));
        assert_eq!(seqs(&last), vec![4]);
    }

    #[test]
    fn spawned_engine_processes_commands_in_order() {
        let (tx, rx, handle) = Engine::spawn(Symbol("AAPL".into()));

        tx.send(place("user_1", Side::Buy, 1500, 10)).unwrap();
        tx.send(place("user_2", Side::Sell, 1500, 10)).unwrap();
        drop(tx);

        let events: Vec<SequencedEvent> = rx.iter().collect();
        handle.join().unwrap();

        assert_eq!(seqs(&events), vec![1, 2, 3]);
    }

    #[test]
    fn engine_stops_when_nobody_listens() {
        let (tx, rx, handle) = Engine::spawn(Symbol("AAPL".into()));

        drop(rx);
        tx.send(place("user_1", Side::Buy, 1500, 10)).unwrap();
        drop(tx);

        handle.join().unwrap();
    }
}
