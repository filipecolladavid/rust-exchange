use std::{
    collections::{HashMap, hash_map::Entry},
    fs, io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
};

use crate::{
    engine::Engine,
    log::CommandLog,
    types::{Command, PublicTrade, Request, SequencedEvent, Symbol},
};

#[derive(Debug, PartialEq, Eq)]
pub enum RegisterError {
    AlreadyRegistered,
    InvalidSymbol,
    Io(io::ErrorKind),
}

#[derive(Debug, PartialEq, Eq)]
pub enum RouteError {
    UnknownSymbol,
    EngineStopped,
}

struct EngineHandle {
    inbox: Sender<Command>,
    events: Receiver<SequencedEvent>,
    thread: JoinHandle<Engine>,
}

pub struct Gateway {
    engines: HashMap<Symbol, EngineHandle>,
    feed: Sender<PublicTrade>,
    subscribers: Arc<Mutex<Vec<Sender<PublicTrade>>>>,
    feed_thread: JoinHandle<()>,
    log_dir: PathBuf,
}

/// The symbol becomes part of a file name, so it must not be able to escape the log directory
fn is_safe_file_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && name.chars().any(|c| c != '.')
}

fn io_error(e: io::Error) -> RegisterError {
    RegisterError::Io(e.kind())
}

impl Gateway {
    pub fn new(log_dir: PathBuf) -> Self {
        let (feed, feed_rx) = mpsc::channel::<PublicTrade>();
        let subscribers = Arc::new(Mutex::new(Vec::<Sender<PublicTrade>>::new()));
        let shared = Arc::clone(&subscribers);
        let feed_thread = thread::spawn(move || {
            for trade in feed_rx {
                shared
                    .lock()
                    .unwrap()
                    .retain(|s| s.send(trade.clone()).is_ok())
            }
        });
        Self {
            engines: HashMap::new(),
            feed,
            subscribers,
            feed_thread,
            log_dir,
        }
    }

    pub fn subscribe(&self) -> Receiver<PublicTrade> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    /// Startup: registers every symbol that has a `<SYMBOL>.log` in the log directory.
    /// A missing directory means a first boot. Files that are not valid symbol logs are skipped.
    pub fn recover_all(&mut self) -> Result<Vec<Symbol>, RegisterError> {
        let entries = match fs::read_dir(&self.log_dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_error(e)),
        };

        let mut symbols = Vec::new();
        for entry in entries {
            let path = entry.map_err(io_error)?.path();
            if path.extension().is_some_and(|ext| ext == "log")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                && is_safe_file_name(stem)
            {
                symbols.push(Symbol(stem.to_string()));
            }
        }
        symbols.sort_by(|a, b| a.0.cmp(&b.0));

        for symbol in &symbols {
            self.register_symbol(symbol.clone())?;
        }
        Ok(symbols)
    }

    /// Registering a new symbol
    /// Opens the symbol's log, rebuilds its book from it and starts its engine
    pub fn register_symbol(&mut self, symbol: Symbol) -> Result<(), RegisterError> {
        if !is_safe_file_name(&symbol.0) {
            return Err(RegisterError::InvalidSymbol);
        }

        match self.engines.entry(symbol.clone()) {
            Entry::Occupied(_) => Err(RegisterError::AlreadyRegistered),
            Entry::Vacant(slot) => {
                fs::create_dir_all(&self.log_dir).map_err(io_error)?;
                let log = CommandLog::open(self.log_dir.join(format!("{}.log", symbol.0)))
                    .map_err(io_error)?;
                let engine = Engine::recover(symbol, log)
                    .map_err(io_error)?
                    .with_broadcast(self.feed.clone());

                let (inbox, events, thread) = engine.start();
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
        drop(self.feed);
        let _ = self.feed_thread.join();

        remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        Event::{self},
        OrderId, Price, Qty, Side, UserId,
    };
    use std::{fs::File, time::Duration};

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

    /// The temp directory is returned too: it must outlive the gateway, or the logs disappear
    fn gateway_with(symbols: &[&str]) -> (tempfile::TempDir, Gateway) {
        let dir = tempfile::tempdir().unwrap();
        let mut gateway = Gateway::new(dir.path().to_path_buf());
        for symbol in symbols {
            gateway.register_symbol(sym(symbol)).unwrap();
        }
        (dir, gateway)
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
        let (_dir, gateway) = gateway_with(&["AAPL", "GOOG"]);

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
        let (_dir, gateway) = gateway_with(&["AAPL", "GOOG"]);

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
        let (_dir, gateway) = gateway_with(&["AAPL"]);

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
        let (_dir, gateway) = gateway_with(&["AAPL", "GOOG"]);
        let result = gateway.route(request("UNKN", "user_1", Side::Buy, 1500, 10));

        assert_eq!(result, Err(RouteError::UnknownSymbol));
        assert!(gateway.events(sym("UNKN")).is_none());

        gateway.shutdown();
    }

    #[test]
    fn registering_twice_is_rejected_and_keeps_the_book() {
        let (_dir, mut gateway) = gateway_with(&["AAPL"]);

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
        let (_dir, gateway) = gateway_with(&["AAPL", "GOOG"]);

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

    #[test]
    fn registering_creates_a_log_file_per_symbol() {
        let (dir, gateway) = gateway_with(&["AAPL", "GOOG"]);

        assert!(dir.path().join("AAPL.log").exists());
        assert!(dir.path().join("GOOG.log").exists());

        gateway.shutdown();
    }

    #[test]
    fn routed_commands_end_up_in_the_symbols_log() {
        let (dir, gateway) = gateway_with(&["AAPL", "GOOG"]);

        let first = request("AAPL", "user_1", Side::Buy, 1500, 10);
        let second = request("AAPL", "user_2", Side::Sell, 1500, 4);
        let other = request("GOOG", "user_1", Side::Buy, 900, 5);
        gateway.route(first.clone()).unwrap();
        gateway.route(second.clone()).unwrap();
        gateway.route(other.clone()).unwrap();

        // Shutdown waits for the engine threads, so every command has been logged by then
        gateway.shutdown();

        let aapl = CommandLog::open(dir.path().join("AAPL.log")).unwrap();
        assert_eq!(
            aapl.read_all().unwrap(),
            vec![(1, first.command), (2, second.command)]
        );
        let goog = CommandLog::open(dir.path().join("GOOG.log")).unwrap();
        assert_eq!(goog.read_all().unwrap(), vec![(1, other.command)]);
    }

    #[test]
    fn symbols_that_could_escape_the_log_directory_are_rejected() {
        let (dir, mut gateway) = gateway_with(&[]);

        for bad in ["", ".", "..", "../evil", "a/b", "a\\b"] {
            assert_eq!(
                gateway.register_symbol(sym(bad)),
                Err(RegisterError::InvalidSymbol),
                "{bad:?} should be rejected"
            );
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        gateway.shutdown();
    }

    #[test]
    fn recover_all_brings_back_every_symbol() {
        let (dir, gateway) = gateway_with(&["AAPL", "GOOG"]);

        let first = request("AAPL", "user_1", Side::Buy, 1500, 10);
        let second = request("GOOG", "user_1", Side::Buy, 1500, 10);

        gateway.route(first).unwrap();
        gateway.route(second).unwrap();

        gateway.shutdown();

        let mut gateway = Gateway::new(dir.path().to_path_buf());
        let result = gateway.recover_all().unwrap();

        assert_eq!(result, [sym("AAPL"), sym("GOOG")]);

        // The books came back too: a crossing sell trades against the recovered buy
        gateway
            .route(request("AAPL", "user_2", Side::Sell, 1500, 10))
            .unwrap();
        let events = recv(&gateway, "AAPL", 2);
        assert_eq!(events[0].seq, 2);
        assert_eq!(events[1].seq, 3);
        assert!(matches!(events[1].event, Event::Trade { .. }));

        gateway.shutdown();
    }

    #[test]
    fn recover_all_on_a_missing_directory_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope");

        let mut gateway = Gateway::new(missing.clone());

        assert_eq!(gateway.recover_all(), Ok(vec![]));
        assert!(!missing.exists());
    }

    #[test]
    fn recover_all_ignores_files_that_are_not_logs() {
        let dir = tempfile::tempdir().unwrap();
        File::create(dir.path().join("notes.txt")).unwrap();
        File::create(dir.path().join("my notes.log")).unwrap();
        File::create(dir.path().join("AAPL.log")).unwrap();

        let mut gateway = Gateway::new(dir.path().to_path_buf());

        assert_eq!(gateway.recover_all(), Ok(vec![sym("AAPL")]));

        gateway.shutdown();
    }

    fn public_trade(symbol: &str, seq: u64, price: u64, qty: u64) -> PublicTrade {
        PublicTrade {
            symbol: sym(symbol),
            seq,
            price: Price(price),
            qty: Qty(qty),
        }
    }

    #[test]
    fn every_subscriber_receives_the_trades() {
        let (_dir, gateway) = gateway_with(&["AAPL"]);
        let first = gateway.subscribe();
        let second = gateway.subscribe();

        gateway
            .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
            .unwrap();
        gateway
            .route(request("AAPL", "user_2", Side::Sell, 1500, 10))
            .unwrap();

        let expected = public_trade("AAPL", 3, 1500, 10);
        assert_eq!(
            first.recv_timeout(Duration::from_secs(2)),
            Ok(expected.clone())
        );
        assert_eq!(second.recv_timeout(Duration::from_secs(2)), Ok(expected));

        gateway.shutdown();
    }

    #[test]
    fn the_feed_merges_all_symbols() {
        let (_dir, gateway) = gateway_with(&["AAPL", "GOOG"]);
        let feed = gateway.subscribe();

        for symbol in ["AAPL", "GOOG"] {
            gateway
                .route(request(symbol, "user_1", Side::Buy, 1500, 10))
                .unwrap();
            gateway
                .route(request(symbol, "user_2", Side::Sell, 1500, 10))
                .unwrap();
        }

        // The order across symbols is not defined
        let mut trades: Vec<PublicTrade> = (0..2)
            .map(|_| feed.recv_timeout(Duration::from_secs(2)).unwrap())
            .collect();
        trades.sort_by(|a, b| a.symbol.0.cmp(&b.symbol.0));

        assert_eq!(
            trades,
            vec![
                public_trade("AAPL", 3, 1500, 10),
                public_trade("GOOG", 3, 1500, 10)
            ]
        );

        gateway.shutdown();
    }
}
