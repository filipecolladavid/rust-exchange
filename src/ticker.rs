use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc::Receiver},
    thread::{self, JoinHandle},
};

use crate::types::{Price, PublicTrade, Symbol};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stats {
    pub last_price: Price,
    pub volume: u64,
    pub trades: u64,
}

pub struct Ticker {
    stats: Arc<Mutex<HashMap<Symbol, Stats>>>,
    thread: JoinHandle<()>,
}

impl Ticker {
    pub fn start(feed: Receiver<PublicTrade>) -> Self {
        let stats: Arc<Mutex<HashMap<Symbol, Stats>>> = Arc::new(Mutex::new(HashMap::new()));
        let shared = Arc::clone(&stats);
        let thread = thread::spawn(move || {
            for trade in feed {
                let stats = match shared.lock().unwrap().get_mut(&trade.symbol) {
                    Some(entry) => {
                        let volume = entry.volume + trade.qty.0;
                        let trades = entry.trades + 1;
                        Stats {
                            last_price: trade.price,
                            volume,
                            trades,
                        }
                    }
                    None => Stats {
                        last_price: trade.price,
                        volume: trade.qty.0,
                        trades: 1,
                    },
                };
                shared.lock().unwrap().insert(trade.symbol, stats);
            }
        });

        Self { stats, thread }
    }

    pub fn snapshot(&self) -> HashMap<Symbol, Stats> {
        self.stats.lock().unwrap().clone()
    }

    pub fn stop(self) -> HashMap<Symbol, Stats> {
        let _ = self.thread.join();
        self.stats.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{self};

    use crate::{
        ticker::{Stats, Ticker},
        types::{Price, PublicTrade, Qty, Symbol},
    };

    fn trade(symbol: &str, seq: u64, price: u64, qty: u64) -> PublicTrade {
        PublicTrade {
            symbol: Symbol(symbol.into()),
            seq,
            price: Price(price),
            qty: Qty(qty),
        }
    }

    #[test]
    pub fn trades_are_received_correctly() {
        let (tx, rx) = mpsc::channel::<PublicTrade>();
        let ticker = Ticker::start(rx);

        let trades = vec![
            trade("AAPL", 3, 1500, 10),
            trade("GOOG", 3, 2800, 2),
            trade("AAPL", 5, 1510, 5),
            trade("AAPL", 7, 1505, 3),
        ];

        for t in trades {
            tx.send(t).unwrap();
        }

        drop(tx);

        let stats = ticker.stop();

        assert_eq!(
            stats[&Symbol("AAPL".into())],
            Stats {
                last_price: Price(1505),
                volume: 18,
                trades: 3
            }
        );
        assert_eq!(
            stats[&Symbol("GOOG".into())],
            Stats {
                last_price: Price(2800),
                volume: 2,
                trades: 1
            }
        );
    }
}
