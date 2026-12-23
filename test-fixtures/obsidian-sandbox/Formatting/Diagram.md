# Where a ticket goes

What came in last month, by bench:

```mermaid
pie title Tickets in November
    "Radio" : 17
    "Bicycle" : 23
    "Sewing" : 9
```

## From door to shelf

```mermaid
flowchart LR
    door([Front door]) --> look{Can we open it?}
    look -->|yes| bench[Bench]
    look -->|no| advice[Advice only]
    subgraph workshop [In the workshop]
        bench --> test[/Safety test/]
        test -. failed .-> bench
    end
    test ==> shelf[(Shelf)]
```

## Asking for a part

The person at the bench waits while the storekeeper looks:

```mermaid
sequenceDiagram
    participant B as Bench
    participant S as Store
    participant W as Wholesaler
    B->>S: Belt, 60 mm?
    activate S
    S->>S: search drawer 7
    alt in the drawer
        S-->>B: here you are
    else none left
        S-)W: order five
        W--)S: Tuesday
        S-->>B: come back on Tuesday
    end
    deactivate S
    Note over B,S: The ticket stays open
```

## States of a ticket

```mermaid
stateDiagram-v2
    [*] --> Waiting
    Waiting --> Open: picked up
    Open --> Waiting: part missing
    Open --> [*]: mended
```
