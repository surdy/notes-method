// Parses notes with an old parser. With two arguments, every note of the corpus in the first,
// into the file of the second. Without any, a list of texts from standard input, to standard
// output. The trees are by text.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import remark from 'remark-parse'
import unified from 'unified'

const trees = {}
let failed = 0

function add(text) {
  try {
    const plain = text.replace(/^\ufeff/, '')
    trees[text] = unified().use(remark, { commonmark: true }).parse(plain)
  } catch {
    failed += 1
  }
}

const [corpus, output] = process.argv.slice(2)
if (corpus) {
  for (const set of ['commonmark', 'gfm', 'handwritten']) {
    for (const entry of readdirSync(join(corpus, set), { recursive: true, withFileTypes: true })) {
      if (!entry.name.endsWith('.md')) continue
      add(readFileSync(join(entry.parentPath, entry.name), 'utf8'))
    }
  }
  writeFileSync(output, JSON.stringify(trees))
  console.log(`${Object.keys(trees).length} different texts, ${failed} failed`)
} else {
  for (const text of JSON.parse(readFileSync(0, 'utf8'))) add(text)
  writeFileSync(1, JSON.stringify(trees))
}
