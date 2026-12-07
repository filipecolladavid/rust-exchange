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