The club log uses callouts for whatever nobody may miss. A callout is a quote whose first line names its type.

A type can be written in any case.

> [!NOTE]
> The slipway is closed from November to March, except for the *rescue boat*.

A line such as `> [!INFO]` starts one:

```markdown
> [!INFO]
> The key hangs behind the clock.
> Take **both** rings, and sign the [[Internal link|key book]].
```

> [!INFO]
> The key hangs behind the clock.
> Take **both** rings, and sign the [[Internal link|key book]].

### All types

An unknown type looks like a note, but see [[#Own types|below]]. These names are built in, and those on one line look the same:

- bug
- danger, error
- example
- failure, missing, fail
- info, todo
- note
- question, faq, help
- quote, cite
- success, done, check
- summary, abstract, tldr
- tip, important, hint
- warning, attention, caution

### Only a title

Text after the type is the title. Nothing has to follow it.

```markdown
> [!TIP] Oil the rowlocks **before** the regatta
```

> [!TIP] Oil the rowlocks **before** the regatta

### Open and closed

A `+` after the brackets makes a callout that is open and can be closed. With `-` it starts closed.

```markdown
> [!FAQ]- Who may steer?
> Anyone who has passed the river test. Ask at the desk for a date.
```

> [!FAQ]- Who may steer?
> Anyone who has passed the river test. Ask at the desk for a date.

### Own types

A stylesheet can add types. The colour is three numbers, `r, g, b`, and the icon is a name or a drawing.

```CSS
.callout[data-callout="high-water"] {
    --callout-color: 20, 90, 160;
    --callout-icon: waves;
    --callout-icon: '<svg><circle r="4"/></svg>';
}
```
