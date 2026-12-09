use std::{
    io,
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
};

use crate::{
    book::OrderBook,
    log::CommandLog,
    types::{Command, PublicTrade, SequencedEvent, Symbol},
};

pub struct Engine {
    symbol: Symbol,
    book: OrderBook,
    seq: u64,
    log: CommandLog,
    broadcast: Option<Sender<PublicTrade>>,
}

impl Engine {
    pub fn new(symbol: Symbol, log: CommandLog) -> Self {
        Engine {
            symbol,
            book: OrderBook::new(),
            seq: 0,
            log,
            broadcast: None,
        }
    }

    pub fn with_broadcast(mut self, feed: Sender<PublicTrade>) -> Self {
        self.broadcast = Some(feed);
        self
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

    pub fn process(&mut self, cmd: Command) -> io::Result<Vec<SequencedEvent>> {
        self.log.append(&cmd)?;
        Ok(self.handle(cmd))
    }

    pub fn run(mut self, inbox: Receiver<Command>, outbox: Sender<SequencedEvent>) -> Self {
        for cmd in inbox {
            let Ok(events) = self.process(cmd) else {
                return self;
            };

            for event in events {
                if let (Some(feed), Some(trade)) =
                    (&self.broadcast, PublicTrade::new(&self.symbol, &event))
                {
                    let _ = feed.send(trade);
                }
                if outbox.send(event).is_err() {
                    return self;
                }
            }
        }
        self
    }

    pub fn start(
        self,
    ) -> (
        Sender<Command>,
        Receiver<SequencedEvent>,
        JoinHandle<Engine>,
    ) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();

        let handle = thread::spawn(move || self.run(cmd_rx, ev_tx));

        (cmd_tx, ev_rx, handle)
    }

    pub fn spawn(
        symbol: Symbol,
        log: CommandLog,
    ) -> (
        Sender<Command>,
        Receiver<SequencedEvent>,
        JoinHandle<Engine>,
    ) {
        Engine::new(symbol, log).start()
    }

    pub fn recover_until(symbol: Symbol, log: CommandLog, until_lsn: u64) -> io::Result<Self> {
        let entries = log.read_all()?;
        let mut engine = Engine::new(symbol, log);
        for (lsn, cmd) in entries {
            if lsn <= until_lsn {
                engine.handle(cmd);
            } else {
                break;
            }
        }
        Ok(engine)
    }

    pub fn recover(symbol: Symbol, log: CommandLog) -> io::Result<Self> {
        Self::recover_until(symbol, log, u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Event, OrderId, Price, Qty, Side, UserId};

    /// The temp directory is returned too: it must outlive the log, or the log file disappears
    fn log() -> (tempfile::TempDir, CommandLog) {
        let dir = tempfile::tempdir().unwrap();
        let log = CommandLog::open(dir.path().join("SYMB.log")).unwrap();
        (dir, log)
    }

    fn engine() -> (tempfile::TempDir, Engine) {
        let (dir, log) = log();
        (dir, Engine::new(Symbol("SYMB".into()), log))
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
        let (_dir, mut engine) = engine();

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
        let (_dir, mut engine) = engine();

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
        let (_dir, mut engine) = engine();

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
        let (_dir, log) = log();
        let (tx, rx, handle) = Engine::spawn(Symbol("SYMB".into()), log);

        tx.send(place("user_1", Side::Buy, 1500, 10)).unwrap();
        tx.send(place("user_2", Side::Sell, 1500, 10)).unwrap();
        drop(tx);

        let events: Vec<SequencedEvent> = rx.iter().collect();
        handle.join().unwrap();

        assert_eq!(seqs(&events), vec![1, 2, 3]);
    }

    #[test]
    fn engine_stops_when_nobody_listens() {
        let (_dir, log) = log();
        let (tx, rx, handle) = Engine::spawn(Symbol("SYMB".into()), log);

        drop(rx);
        tx.send(place("user_1", Side::Buy, 1500, 10)).unwrap();
        drop(tx);

        handle.join().unwrap();
    }

    #[test]
    fn failed_append_means_the_command_is_not_processed() {
        let (_dir, mut engine) = engine();
        engine
            .process(place("user_1", Side::Buy, 1500, 10))
            .unwrap();

        engine.log.fail_appends = true;
        let result = engine.process(place("user_2", Side::Sell, 1500, 10));

        assert!(result.is_err());
        assert_eq!(engine.seq, 1);
        assert_eq!(engine.log.read_all().unwrap().len(), 1);

        // Retrying the same command behaves as if the failed attempt never happened:
        // it trades against order 1, and the order ids and seq numbers continue without gaps
        engine.log.fail_appends = false;
        let retried = engine
            .process(place("user_2", Side::Sell, 1500, 10))
            .unwrap();

        assert_eq!(seqs(&retried), vec![2, 3]);
        assert!(matches!(
            retried[0].event,
            Event::Accepted {
                order_id: OrderId(2),
                ..
            }
        ));
        assert!(matches!(
            retried[1].event,
            Event::Trade {
                maker_order: OrderId(1),
                taker_order: OrderId(2),
                ..
            }
        ));
        assert_eq!(engine.log.read_all().unwrap().len(), 2);
    }

    #[test]
    fn engine_stops_when_the_log_fails() {
        let (_dir, mut log) = log();
        log.fail_appends = true;
        let (tx, rx, handle) = Engine::spawn(Symbol("SYMB".into()), log);

        tx.send(place("user_1", Side::Buy, 1500, 10)).unwrap();
        drop(tx);

        let engine = handle.join().unwrap();
        let events: Vec<SequencedEvent> = rx.try_iter().collect();

        assert!(events.is_empty());
        assert_eq!(engine.seq, 0);
        assert!(engine.log.read_all().unwrap().is_empty());
    }

    // Recovery

    fn script() -> Vec<Command> {
        vec![
            place("user_1", Side::Buy, 1500, 10),
            place("user_2", Side::Buy, 1499, 5),
            place("user_3", Side::Sell, 1500, 4),
            place("user_3", Side::Buy, 1500, 0),
            cancel("user_2", 2),
            cancel("user_2", 99),
            place("user_4", Side::Sell, 1510, 5),
            place("user_4", Side::Sell, 1500, 3),
        ]
    }

    fn next_commands() -> Vec<Command> {
        vec![
            place("user_5", Side::Sell, 1500, 3),
            place("user_6", Side::Buy, 1510, 2),
            cancel("user_1", 1),
            place("user_7", Side::Buy, 1400, 1),
        ]
    }

    fn log_with(commands: &[Command]) -> (tempfile::TempDir, CommandLog) {
        let (dir, mut log) = log();
        for cmd in commands {
            log.append(cmd).unwrap();
        }
        (dir, log)
    }

    fn live_engine_after(commands: &[Command]) -> (tempfile::TempDir, Engine) {
        let (dir, mut engine) = engine();
        for cmd in commands {
            engine.process(cmd.clone()).unwrap();
        }
        (dir, engine)
    }

    fn recovered_engine_until(commands: &[Command], lsn: u64) -> (tempfile::TempDir, Engine) {
        let (dir, log) = log_with(commands);
        let engine = Engine::recover_until(Symbol("SYMB".into()), log, lsn).unwrap();
        (dir, engine)
    }

    fn recovered_engine(commands: &[Command]) -> (tempfile::TempDir, Engine) {
        recovered_engine_until(commands, u64::MAX)
    }

    #[test]
    fn recovered_engine_behaves_like_the_live_one() {
        let (_live_dir, mut live) = live_engine_after(&script());
        let (_dir, mut recovered) = recovered_engine(&script());

        assert_eq!(recovered.seq, live.seq);

        for cmd in next_commands() {
            let from_live = live.process(cmd.clone()).unwrap();
            let from_recovered = recovered.process(cmd).unwrap();
            assert_eq!(from_recovered, from_live);
        }
    }

    #[test]
    fn recovery_does_not_append_to_the_log() {
        let (_dir, recovered) = recovered_engine(&script());

        let expected: Vec<(u64, Command)> = script()
            .into_iter()
            .enumerate()
            .map(|(i, cmd)| (i as u64 + 1, cmd))
            .collect();
        assert_eq!(recovered.log.read_all().unwrap(), expected);
    }

    #[test]
    fn recovered_engine_appends_after_the_existing_entries() {
        let (_dir, mut recovered) = recovered_engine(&script());

        recovered
            .process(place("user_5", Side::Buy, 1400, 1))
            .unwrap();

        let entries = recovered.log.read_all().unwrap();
        assert_eq!(entries.len(), script().len() + 1);
        assert_eq!(entries.last().unwrap().0, script().len() as u64 + 1);
    }

    #[test]
    fn recovering_an_empty_log_gives_a_fresh_engine() {
        let (_dir, mut recovered) = recovered_engine(&[]);

        assert_eq!(recovered.seq, 0);

        let events = recovered
            .process(place("user_1", Side::Buy, 1500, 10))
            .unwrap();
        assert_eq!(seqs(&events), vec![1]);
        assert!(matches!(
            events[0].event,
            Event::Accepted {
                order_id: OrderId(1),
                ..
            }
        ));
    }

    #[test]
    fn recovers_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("SYMB.log");

        let mut before_crash = Engine::new(
            Symbol("SYMB".into()),
            CommandLog::open(path.clone()).unwrap(),
        );
        for cmd in script() {
            before_crash.process(cmd).unwrap();
        }
        drop(before_crash);

        let reopened = CommandLog::open(path).unwrap();
        let mut recovered = Engine::recover(Symbol("SYMB".into()), reopened).unwrap();
        let (_live_dir, mut live) = live_engine_after(&script());

        assert_eq!(recovered.seq, live.seq);
        for cmd in next_commands() {
            let from_live = live.process(cmd.clone()).unwrap();
            let from_recovered = recovered.process(cmd).unwrap();
            assert_eq!(from_recovered, from_live);
        }
    }

    #[test]
    fn recover_until_matches_a_live_engine_at_every_lsn() {
        let commands = script();

        for n in 0..=commands.len() {
            let (_live_dir, mut live) = live_engine_after(&commands[..n]);
            let (_dir, mut recovered) = recovered_engine_until(&commands, n as u64);

            assert_eq!(recovered.seq, live.seq, "seq differs at lsn {n}");

            for cmd in next_commands() {
                let from_live = live.process(cmd.clone()).unwrap();
                let from_recovered = recovered.process(cmd).unwrap();
                assert_eq!(from_recovered, from_live, "events differ at lsn {n}");
            }
        }
    }

    #[test]
    fn recover_until_past_the_end_is_a_full_recovery() {
        let (_full_dir, full) = recovered_engine(&script());
        let (_dir, past_end) = recovered_engine_until(&script(), script().len() as u64 + 100);

        assert_eq!(past_end.seq, full.seq);
    }

    #[test]
    fn seq_counts_events_not_commands() {
        // Command 3 is the sell that crosses: Accepted + Trade, so two events for one lsn
        let (_dir, recovered) = recovered_engine_until(&script(), 3);

        assert_eq!(recovered.seq, 4);
    }

    #[test]
    fn recover_until_does_not_touch_the_log() {
        let (_dir, recovered) = recovered_engine_until(&script(), 3);

        assert_eq!(recovered.log.read_all().unwrap().len(), script().len());
    }

    // Live feed

    /// Runs the commands through a started engine that publishes to a feed.
    /// Returns everything the engine answered and everything it published.
    fn run_with_feed(commands: &[Command]) -> (Vec<SequencedEvent>, Vec<PublicTrade>) {
        let (_dir, engine) = engine();
        let (feed_tx, feed_rx) = mpsc::channel();
        let (tx, rx, handle) = engine.with_broadcast(feed_tx).start();

        for cmd in commands {
            tx.send(cmd.clone()).unwrap();
        }
        drop(tx);

        let events: Vec<SequencedEvent> = rx.iter().collect();
        handle.join().unwrap();

        (events, feed_rx.try_iter().collect())
    }

    #[test]
    fn a_trade_is_published_to_the_feed() {
        let (_events, published) = run_with_feed(&[
            place("user_1", Side::Buy, 1500, 10),
            place("user_2", Side::Sell, 1500, 10),
        ]);

        assert_eq!(
            published,
            vec![PublicTrade {
                symbol: Symbol("SYMB".into()),
                seq: 3,
                price: Price(1500),
                qty: Qty(10),
            }]
        );
    }

    #[test]
    fn nothing_is_published_without_a_trade() {
        let (events, published) = run_with_feed(&[
            place("user_1", Side::Buy, 1500, 10),
            place("user_1", Side::Buy, 1500, 0),
            cancel("user_1", 1),
            cancel("user_1", 99),
        ]);

        assert_eq!(events.len(), 4);
        assert!(published.is_empty());
    }

    #[test]
    fn recovery_publishes_nothing_but_live_trades_after_it_do() {
        let (_dir, recovered) = recovered_engine(&script());
        let seq_after_recovery = recovered.seq;
        let (feed_tx, feed_rx) = mpsc::channel();

        let recovered = recovered.with_broadcast(feed_tx);

        // The script contains trades, but replaying them must not publish them again
        assert!(feed_rx.try_recv().is_err());

        let (tx, rx, handle) = recovered.start();
        tx.send(place("user_8", Side::Buy, 2000, 1)).unwrap();
        drop(tx);
        let _events: Vec<SequencedEvent> = rx.iter().collect();
        handle.join().unwrap();

        let published: Vec<PublicTrade> = feed_rx.try_iter().collect();
        assert_eq!(published.len(), 1);
        // Accepted + Trade, so the trade is the second new event
        assert_eq!(published[0].seq, seq_after_recovery + 2);
    }
}
