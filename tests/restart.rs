use std::time::Duration;

use rust_exchange::{
    gateway::{Gateway, RegisterError},
    types::{Command, Event, OrderId, Price, Qty, Request, SequencedEvent, Side, Symbol, UserId},
};

fn request(symbol: &str, user: &str, side: Side, price: u64, qty: u64) -> Request {
    Request {
        symbol: Symbol(symbol.into()),
        command: Command::Place {
            user: UserId(user.into()),
            side,
            price: Price(price),
            qty: Qty(qty),
        },
    }
}

fn recv(gateway: &Gateway, symbol: &str, count: usize) -> Vec<SequencedEvent> {
    let events = gateway.events(Symbol(symbol.into())).unwrap();
    (0..count)
        .map(|_| events.recv_timeout(Duration::from_secs(2)).unwrap())
        .collect()
}

fn seqs(events: &[SequencedEvent]) -> Vec<u64> {
    events.iter().map(|e| e.seq).collect()
}

#[test]
fn a_restarted_gateway_recovers_its_books() {
    let dir = tempfile::tempdir().unwrap();

    let mut first = Gateway::new(dir.path().to_path_buf());
    first.register_symbol(Symbol("AAPL".into())).unwrap();
    first
        .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
        .unwrap();
    assert_eq!(seqs(&recv(&first, "AAPL", 1)), vec![1]);
    first.shutdown();

    let mut second = Gateway::new(dir.path().to_path_buf());
    second.register_symbol(Symbol("AAPL".into())).unwrap();
    second
        .route(request("AAPL", "user_2", Side::Sell, 1500, 10))
        .unwrap();

    let events = recv(&second, "AAPL", 2);
    assert_eq!(seqs(&events), vec![2, 3]);
    assert!(matches!(
        events[1].event,
        Event::Trade {
            maker_order: OrderId(1),
            taker_order: OrderId(2),
            ..
        }
    ));
    second.shutdown();
}

#[test]
fn symbols_recover_independently() {
    let dir = tempfile::tempdir().unwrap();

    let mut first = Gateway::new(dir.path().to_path_buf());
    first.register_symbol(Symbol("AAPL".into())).unwrap();
    first.register_symbol(Symbol("GOOG".into())).unwrap();
    first
        .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
        .unwrap();
    first.shutdown();

    let mut second = Gateway::new(dir.path().to_path_buf());
    second.register_symbol(Symbol("AAPL".into())).unwrap();
    second.register_symbol(Symbol("GOOG".into())).unwrap();

    second
        .route(request("GOOG", "user_1", Side::Buy, 1500, 10))
        .unwrap();
    assert_eq!(seqs(&recv(&second, "GOOG", 1)), vec![1]);

    second
        .route(request("AAPL", "user_1", Side::Buy, 1499, 10))
        .unwrap();
    assert_eq!(seqs(&recv(&second, "AAPL", 1)), vec![2]);
    second.shutdown();
}

#[test]
fn an_unsafe_symbol_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");

    let mut gateway = Gateway::new(logs.clone());
    let result = gateway.register_symbol(Symbol("../evil".into()));

    assert_eq!(result, Err(RegisterError::InvalidSymbol));
    assert!(!dir.path().join("evil.log").exists());
    assert!(!logs.exists());
    gateway.shutdown();
}

#[test]
fn a_fresh_gateway_recovers_everything_on_startup() {
    let dir = tempfile::tempdir().unwrap();

    let mut first = Gateway::new(dir.path().to_path_buf());
    first.register_symbol(Symbol("AAPL".into())).unwrap();
    first.register_symbol(Symbol("GOOG".into())).unwrap();
    first
        .route(request("AAPL", "user_1", Side::Buy, 1500, 10))
        .unwrap();
    first
        .route(request("GOOG", "user_1", Side::Sell, 2800, 5))
        .unwrap();
    first.shutdown();

    // No register_symbol calls: the gateway finds the symbols in the log directory
    let mut second = Gateway::new(dir.path().to_path_buf());
    let recovered = second.recover_all().unwrap();
    assert_eq!(
        recovered,
        vec![Symbol("AAPL".into()), Symbol("GOOG".into())]
    );

    second
        .route(request("AAPL", "user_2", Side::Sell, 1500, 10))
        .unwrap();
    let aapl = recv(&second, "AAPL", 2);
    assert_eq!(seqs(&aapl), vec![2, 3]);
    assert!(matches!(
        aapl[1].event,
        Event::Trade {
            maker_order: OrderId(1),
            taker_order: OrderId(2),
            ..
        }
    ));

    second
        .route(request("GOOG", "user_2", Side::Buy, 2800, 5))
        .unwrap();
    let goog = recv(&second, "GOOG", 2);
    assert_eq!(seqs(&goog), vec![2, 3]);
    assert!(matches!(goog[1].event, Event::Trade { .. }));

    second.shutdown();
}
