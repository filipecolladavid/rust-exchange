# Rust Stock Exchange
The goal of this project is to simulate a Stock Exchange in Rust.  
Based on this explanation: [Youtube Video](https://www.youtube.com/watch?v=b1e4t2k2KJY)

## Design

```mermaid
flowchart LR
    C1([Client 1]) --> G
    C2([Client 2]) --> G
    C3([Client N]) --> G

    G[Gateway<br/>route by symbol]

    G -->|AAPL| I1
    G -->|GOOG| I2
    G -->|...| I3

    subgraph E1[Symbol Engine: AAPL, own thread]
        I1[/inbox mpsc/] --> B1[(Order book<br/>single writer, no locks)]
    end

    subgraph E2[Symbol Engine: GOOG, own thread]
        I2[/inbox mpsc/] --> B2[(Order book)]
    end

    subgraph E3[Symbol Engine: ...]
        I3[/inbox mpsc/] --> B3[(Order book)]
    end

    I1 -. commands, before processing .-> W1[[Input log / WAL<br/>per symbol]]
    I2 -.-> W2[[Input log / WAL]]
    I3 -.-> W3[[Input log / WAL]]

    B1 -->|trades, no user ids| F
    B2 --> F
    B3 --> F

    F{{Global live feed<br/>anonymized}} --> S1([Subscriber 1])
    F --> S2([Subscriber N])
```

- **Gateway** routes each order or cancel to the inbox of its symbol.
- **Symbol engine** owns its book on a single thread. Inbox order gives price-time priority (fairness).
- **WAL** records every command before it is processed, so state can be rebuilt by replaying up to any `seq`.
- **Live feed** carries trade events only, with user ids stripped.

## Terminology

### Market
| Term | Meaning |
|---|---|
| **Symbol / ticker** | The short name of a stock, e.g. `AAPL`. Each symbol has its own order book. |
| **Order** | A request to buy or sell a quantity of a symbol at a price. |
| **Limit order** | An order with a price limit: a buy pays *up to* it, a sell accepts *at least* it. The only type supported for now. |
| **Bid** | A buy order. The **best bid** is the highest price a buyer is willing to pay. |
| **Ask** | A sell order. The **best ask** is the lowest price a seller will accept. |
| **Order book** | All resting orders of one symbol, split into bids (highest price first) and asks (lowest price first). |
| **Price level** | All resting orders at one exact price, kept in arrival order (a queue). |
| **Top of book** | The best bid and the best ask. Derived from the book, never stored separately. |
| **Spread** | `best ask - best bid`. In a healthy book it is always positive. |
| **Depth** | The total quantity resting at a price level (or across levels). |
| **Tick** | The smallest price unit. Prices are stored as integer ticks (33.30 is `3330`), never as floats. |

### Matching
| Term | Meaning |
|---|---|
| **Cross** | A buy and a sell cross when they agree on a price: the buyer will pay at least what the seller asks (`best ask <= buy price`, or `best bid >= sell price`). Crossing orders trade; non-crossing orders rest in the book. |
| **Resting order** | An order waiting in the book for a match. |
| **Maker** | The resting order that was already in the book. |
| **Taker** | The incoming order that matches against the book. |
| **Trade** | One match between a maker and a taker. Always executes at the **maker's price**. |
| **Fill / partial fill** | An order is filled when its whole quantity traded. A partial fill traded only part of it, and the rest keeps resting. |
| **Sweep** | An incoming order big enough to consume several price levels, so it can trade at several prices. |
| **Cancel** | A request to remove a resting order. It only succeeds if the order has not been (fully) filled yet. |
| **Price-time priority** | Best price first; at the same price, the earliest order first. |

### System
| Term | Meaning |
|---|---|
| **Command** | An input to the engine: place an order or cancel one. |
| **Event** | An output of the engine: accepted, trade, cancelled, rejected. |
| **Sequence number (`seq`)** | The position of a command or event in a symbol's stream. It decides who was first, which makes fairness and replay possible. |
| **WAL (write-ahead log)** | Append-only log of commands, written before they are processed. |
| **Replay** | Rebuilding the book by feeding the logged commands to a fresh engine. It works because the engine is deterministic. |
| **Gateway** | The entry point that validates requests and routes them to the engine of their symbol. |