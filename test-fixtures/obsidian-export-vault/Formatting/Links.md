#### To the web

An address works alone, or with a text in front of it.

```md
http://example.com - no brackets
[Tide table](http://example.com)
```

http://example.com - no brackets
[Tide table](http://example.com)

#### To the app

An `obsidian:` address opens a note from outside. It can hold a path, in which some characters have to be encoded:

```md
[Open the log](obsidian://open?path=C:%2Fclub%2Flog%2Fmarch.md)
```

[Open the log](obsidian://open?path=C:%2Fclub%2Flog%2Fmarch.md)

or the names of a vault and a file:

```md
[Open the log](obsidian://open?vault=RowingClub&file=March.md)
```

[Open the log](obsidian://open?vault=RowingClub&file=March.md)

#### With spaces

A space ends the address, unless it is written as `%20`. The second of these is no link:

```md
[All formats](Format%20your%20notes)
```

[All formats](Format%20your%20notes)
[All formats](Format your notes.md)

Pointed brackets, `<>`, work as well:

```md
[Format your notes](<Format your notes>)
```

[Format your notes](<Format your notes>)
