use std::{
    env,
    io::{self, BufRead},
    sync::mpsc::Receiver,
    time::Duration,
};

use rust_exchange::{
    gateway::Gateway,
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
    // Usage: rust-exchange <log_dir> [SYMBOL...]
    let mut args = env::args().skip(1);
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
            Ok(()) => print_events(&symbol, gateway.events(symbol.clone()).unwrap()),
            Err(e) => println!("error: {e:?} {}", symbol.0),
        }
    }

    gateway.shutdown();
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
