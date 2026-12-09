use std::{
    env,
    io::{self, BufRead},
    sync::mpsc::Receiver,
    thread,
    time::Duration,
};

use rust_exchange::{
    gateway::Gateway,
    ticker::Ticker,
    types::{Command, OrderId, Price, Qty, Request, SequencedEvent, Side, Symbol, UserId},
};

fn parse(line: &str) -> Result<Request, String> {
    let words: Vec<&str> = line.split_whitespace().collect();

    let command = match words.as_slice() {
        [_, side, price, qty, user] if is_side(side) => Command::Place {
            user: UserId((*user).into()),
            side: if side.eq_ignore_ascii_case("buy") {
                Side::Buy
            } else {
                Side::Sell
            },
            price: Price(number(price, "price")?),
            qty: Qty(number(qty, "qty")?),
        },
        [_, op, order_id, user] if op.eq_ignore_ascii_case("cancel") => Command::Cancel {
            user: UserId((*user).into()),
            order_id: OrderId(number(order_id, "order id")?),
        },
        _ => {
            return Err(
                "expected `SYMBOL buy|sell PRICE QTY USER` or `SYMBOL cancel ORDER_ID USER`".into(),
            );
        }
    };

    Ok(Request {
        symbol: Symbol(words[0].into()),
        command,
    })
}

fn is_side(word: &str) -> bool {
    word.eq_ignore_ascii_case("buy") || word.eq_ignore_ascii_case("sell")
}

fn number(word: &str, what: &str) -> Result<u64, String> {
    word.parse()
        .map_err(|_| format!("{what} must be a number, got `{word}`"))
}

fn print_events(symbol: &Symbol, events: &Receiver<SequencedEvent>) {
    while let Ok(e) = events.recv_timeout(Duration::from_millis(200)) {
        println!("{} #{} {:?}", symbol.0, e.seq, e.event);
    }
}

fn main() {
    // Usage: rust-exchange <log_dir> [--live] [SYMBOL...]
    // --live: no per-command events, only the public trades as they happen
    let mut args: Vec<String> = env::args().skip(1).collect();
    let live = args.iter().any(|a| a == "--live");
    args.retain(|a| a != "--live");
    let mut args = args.into_iter();
    let dir = args.next().unwrap_or_else(|| "data".into());
    let wanted: Vec<Symbol> = args.map(Symbol).collect();

    let mut gateway = Gateway::new(dir.into());

    let recovered = gateway.recover_all().expect("recovery failed");
    if recovered.is_empty() {
        println!("fresh start");
    } else {
        let names: Vec<&str> = recovered.iter().map(|s| s.0.as_str()).collect();
        println!("recovered: {}", names.join(", "));
    }

    // Symbols from the arguments that were not on disk yet
    for symbol in wanted.into_iter().filter(|s| !recovered.contains(s)) {
        match gateway.register_symbol(symbol.clone()) {
            Ok(()) => println!("registered: {}", symbol.0),
            Err(e) => {
                eprintln!("cannot register {}: {e:?}", symbol.0);
                std::process::exit(1);
            }
        }
    }

    let ticker = Ticker::start(gateway.subscribe());
    let tape = live.then(|| {
        let feed = gateway.subscribe();
        thread::spawn(move || {
            for t in feed {
                println!(
                    "{:<6} {:>6} x {:<4} #{}",
                    t.symbol.0, t.price.0, t.qty.0, t.seq
                );
            }
        })
    });

    for line in io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }

        let request = match parse(&line) {
            Ok(request) => request,
            Err(e) => {
                println!("error: {e}");
                continue;
            }
        };

        let symbol = request.symbol.clone();
        match gateway.route(request) {
            Ok(()) => {
                let events = gateway.events(symbol.clone()).unwrap();
                if live {
                    // Nobody reads the events in live mode, but the channel must not pile up
                    events.try_iter().for_each(drop);
                } else {
                    print_events(&symbol, events);
                }
            }
            Err(e) => println!("error: {e:?} {}", symbol.0),
        }
    }

    gateway.shutdown();
    if let Some(tape) = tape {
        let _ = tape.join();
    }

    let mut stats: Vec<_> = ticker.stop().into_iter().collect();
    stats.sort_by(|a, b| a.0.0.cmp(&b.0.0));
    for (symbol, s) in stats {
        println!(
            "{} last {} volume {} trades {}",
            symbol.0, s.last_price.0, s.volume, s.trades
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_place() {
        assert_eq!(
            parse("AAPL buy 1500 10 alice"),
            Ok(Request {
                symbol: Symbol("AAPL".into()),
                command: Command::Place {
                    user: UserId("alice".into()),
                    side: Side::Buy,
                    price: Price(1500),
                    qty: Qty(10),
                },
            })
        );
    }

    #[test]
    fn side_is_case_insensitive() {
        let request = parse("AAPL SELL 1500 10 bob").unwrap();
        assert!(matches!(
            request.command,
            Command::Place {
                side: Side::Sell,
                ..
            }
        ));
    }

    #[test]
    fn parses_a_cancel() {
        assert_eq!(
            parse("AAPL cancel 7 alice"),
            Ok(Request {
                symbol: Symbol("AAPL".into()),
                command: Command::Cancel {
                    user: UserId("alice".into()),
                    order_id: OrderId(7),
                },
            })
        );
    }

    #[test]
    fn bad_lines_are_errors_not_panics() {
        for line in [
            "",
            "AAPL",
            "AAPL buy",
            "AAPL buy 1500 10",
            "AAPL hold 1500 10 alice",
            "AAPL buy abc 10 alice",
            "AAPL buy 1500 -3 alice",
            "AAPL cancel x alice",
            "AAPL buy 1500 10 alice extra",
        ] {
            assert!(parse(line).is_err(), "{line:?} should not parse");
        }
    }
}
