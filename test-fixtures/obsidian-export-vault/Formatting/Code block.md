The ticket printer runs on a few small files. This is what is in them.

~~~
no language, and tildes for a fence
    four blanks stay four blanks
~~~

## How a ticket looks

```css
.ticket[data-state="waiting"] {
  border-left: 4px solid orange;
}

#queue > li:first-child::before {
  content: "next";
}
```

## How the fuse is chosen

```js
const supply = { volts: 12, label: "bench two" };

// Round up to a value that is in the drawer.
function fuseFor(watts, drawer = [1, 2, 5, 10]) {
  if (watts <= 0) return null;
  const amps = watts / supply.volts;
  return drawer.find((size) => size >= amps) ?? "ask";
}

console.log(`${supply.label}: ${fuseFor(30)} A`);
```

## How the count is made

```python
def waiting(tickets: list[dict]) -> int:
    """Tickets that nobody has picked up."""
    return sum(1 for t in tickets if t["state"] == "waiting")
```

## What a finished report looks like

````markdown
# Radio, brown, no sound

The **volume control** was *dirty*, not ~~broken~~.

> Owner says it hummed for a week.

- cleaned with `contact cleaner`
- tested against [the chart][chart]

| Point | Volts |
| ----- | ----- |
| A     | 8.9   |

```text
hum gone
```

[chart]: https://example.com/chart "Voltages"
````

## Without any fence

Four blanks in front of each line do it as well:

    mend --list
    mend --close 118

1. Below a numbered line it moves in as far as the words do:

   ```sh
   mend --print 118 | lp
   ```

2. The next item follows.
