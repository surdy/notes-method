// The names of character-entities 1.2.4, without its mistakes.
//
// For each name of old HTML the package also has it without its last letter, such as `cop`. HTML has no such
// names, and Obsidian leaves them as text. Four of them are names of something else, which has the wrong
// character there: captured are `par` and `ord`, and the other two are from the HTML Standard.
const others = { ecir: '\u2256', ocir: '\u229a', ord: '\u2a5d', par: '\u2225' }

export function corrected(all, old) {
  const cut = (name) => Object.keys(old).some((it) => it.slice(0, -1) === name && old[it] === all[name])
  const names = Object.keys(all).filter((name) => !cut(name) || others[name])
  if (names.length !== 2125) throw new Error(`unexpected: ${names.length} names`)
  return Object.fromEntries(names.map((name) => [name, others[name] ?? all[name]]))
}
