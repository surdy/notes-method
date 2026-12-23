// Parses every note of the visible corpus with an old parser and writes all trees to one file.
import { readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import remark from 'remark-parse'
import unified from 'unified'

const [corpus, output] = process.argv.slice(2)
const trees = {}
let failed = 0
for (const set of ['commonmark', 'gfm', 'handwritten']) {
  for (const entry of readdirSync(join(corpus, set), { recursive: true, withFileTypes: true })) {
    if (!entry.name.endsWith('.md')) continue
    const text = readFileSync(join(entry.parentPath, entry.name), 'utf8')
    try {
      const plain = text.replace(/^\ufeff/, '')
      trees[text] = unified().use(remark, { commonmark: true }).parse(plain)
    } catch {
      failed += 1
    }
  }
}
writeFileSync(output, JSON.stringify(trees))
console.log(`${Object.keys(trees).length} different texts, ${failed} failed`)
