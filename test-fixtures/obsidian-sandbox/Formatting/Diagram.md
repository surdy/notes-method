A `mermaid` block becomes a drawing. Its [manual](https://example.com/mermaid/) has all kinds of diagrams, and [this page](https://example.com/mermaid-editor) lets you try them.

<pre><code>```mermaid
sequenceDiagram
    Cox->>+Bow: Ready at the front?
    Cox->>+Bow: Anything in the way?
    Bow-->>-Cox: One swan, moving off
    Bow-->>-Cox: All clear!
```</code></pre>

```mermaid
sequenceDiagram
    Cox->>+Bow: Ready at the front?
    Cox->>+Bow: Anything in the way?
    Bow-->>-Cox: One swan, moving off
    Bow-->>-Cox: All clear!
```

The boxes of a flow chart can be links to notes:
<pre><code>```mermaid
graph TD

Slipway --> River

class Slipway,River internal-link;
```</code></pre>

The name of a note can be long, and then its box gets a short one of its own: ^b0a7e5
<pre><code>```mermaid
graph TD

ramp[Rules for the slipway in winter]
water[River]

ramp --> water

class ramp,water internal-link;
```</code></pre>

Only what is in the brackets is drawn. The short names are for the arrows and for the last line.

Put quotes around a name with unusual characters, such as
`"⚓ mooring"`
Together with the [[Format your notes#^b0a7e5|short names]] this gives
`pier["⚓ mooring"]`