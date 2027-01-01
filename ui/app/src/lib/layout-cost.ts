/**
 * How much work it is for a browser to lay out some elements, before it does. This is counted on what is to be put into
 * the page: letters that were written as codes are letters there, and a word is one also where it goes on in other elements.
 *
 * The numbers are measured in Chromium and WebKit, with narrow columns and with styles that break words. One is about 12 µs
 * on a computer that is not fast: an element, or 40 letters in a block of code.
 */

/** These take a browser longer than others, as much as so many. */
export const HEAVY = new Map(
	Object.entries({ audio: 100, video: 100, details: 15, input: 10, marquee: 2500, pre: 5, ruby: 30, select: 10, td: 4, th: 4 })
);
/** Where one ends or starts, the browser begins a new line. So what is before it is laid out for itself. */
export const BLOCKS = new Set([
	...['address', 'article', 'aside', 'blockquote', 'caption', 'center', 'dd', 'details', 'dir', 'div', 'dl', 'dt'],
	...['fieldset', 'figcaption', 'figure', 'footer', 'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'hgroup', 'hr'],
	...['legend', 'li', 'main', 'menu', 'nav', 'ol', 'p', 'pre', 'section', 'summary', 'table', 'ul']
]);
/** Each of these is laid out in one go, with all that is in it. */
export const WHOLE = new Set(['audio', 'optgroup', 'option', 'picture', 'select', 'svg', 'textarea', 'video']);

/** WebKit makes a player for each when it comes into the page. That is no layout, but takes as long as so many elements more. */
const PLAYER = 800;

/** These are as wide as what is in them, so the browser looks at all of it when something is added. */
const WIDTHS = new Set(['fieldset', 'marquee']);
/** In a table or a `select`, a line ends there too. */
export const LINES = new Set(['br', 'optgroup', 'option', 'select', 'tbody', 'td', 'textarea', 'tfoot', 'th', 'thead', 'tr']);
/** Attributes that are shown as text. */
const SHOWN = ['alt', 'label', 'placeholder', 'value'];

/** So many letters are as much work as an element, where lines are not broken, */
export const LETTERS = 40;
/** and where they are. */
const WRAPPED = 30;
/** From here on it takes half a second to lay out one line of text, or up to two with many scripts in it. */
const LONG_LINE = 40_000;
/** And so many texts in one line, with the elements around them, are laid out once more for each stretch that is added. */
const MANY_TEXTS = 4000;
/** From here on it is not a word that somebody has written. */
const LONG_WORD = 100;

const RTL = /[\u0590-\u08ff\ufb1d-\ufdff\ufe70-\ufeff\u{10800}-\u{10fff}\u{1e800}-\u{1efff}]/u;
const [PLAIN, LINE, SPACE, WIDE, TURN, MARK, ACCENT, RIGHT, OTHER, NUMBER] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10];
/** What each letter is, as far as it was asked for. */
const kinds = new Uint8Array(0x110000);

function kindOf(code: number): number {
	if (kinds[code] !== 0) return kinds[code];
	const letter = String.fromCodePoint(code);
	const isIt = (kind: RegExp) => kind.test(letter);
	let kind = PLAIN;
	if (code === 10) kind = LINE;
	else if (isIt(/[^\S\u00a0\u202f\ufeff]/)) kind = SPACE;
	else if (isIt(/[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/)) kind = TURN;
	else if (isIt(/\p{M}/u)) kind = isIt(/\p{Script=Inherited}/u) ? ACCENT : MARK;
	else if (isIt(RTL)) kind = RIGHT;
	else if (isIt(/[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\u3000-\u303f\uac00-\ud7a3\uff00-\uffef]/u)) kind = WIDE;
	else if (code >= 0x590 && !(code >= 0x1e00 && code < 0x200b) && !(code >= 0x2010 && code < 0x2060)) kind = OTHER;
	else if (isIt(/\p{N}/u)) kind = NUMBER;
	kinds[code] = kind;
	return kind;
}

/** Letters that usual fonts move no nearer to a space, or to one another. The scripts that are not here have hardly any kerning. */
const APART = new Set(
	Array.from(' \t\n\r\f\u00a0abcdeghilmnopqsuBCDEGHIMNOQRSUZ023456789абвеийлмнопрсшыьяαεηικμνοπσςω', (it) => it.charCodeAt(0))
);
/** After the Latin ones. */
const isOfOthers = (code: number) => code > 0x24f;
const isApart = (code: number) => APART.has(code) || (code >= 0x590 && !(code >= 0x1e00 && code < 0x2070));

/**
 * What a style does to the letters. With `usual` they are as in any text, so it is known which ones are moved nearer. With `other`,
 * any could be, and without kerning none is. With `slow`, the browser also places them again for each line without kerning. What is
 * `unsure` counts as that in columns, and elsewhere only for other scripts: no style but small capitals was slow for Latin letters there,
 * with up to 300 KB in one paragraph, and `white-space: pre-wrap` for Arabic.
 */
export type Look = 'usual' | 'other' | 'unsure' | 'slow';

/**
 * All that a note can say was measured with letters, digits, signs, Arabic and long words in narrow columns, in both browsers
 * (2026-12-31). What is in neither list is unsure, also if it is new.
 */
const USUAL_STYLES =
	/^(?:accent-color|background(?:-color|-image)?|border(?:-[a-z-]+)?|box-sizing|color|column(?:s|-count|-gap)|display|font-size|(?:row-)?gap|(?:min-|max-)?(?:width|height|inline-size|block-size)|line-(?:break|height)|list-style(?:-[a-z]+)?|(?:margin|padding)(?:-[a-z-]+)?|object-fit|opacity|overflow-(?:wrap|x)|tab-size|text-(?:align|decoration|indent|justify|underline|wrap)(?:-[a-z-]+)?|vertical-align|word-(?:break|wrap))$/;
/** These choose other letters, other fonts, or other places for them. */
const OTHER_STYLES = /^(?:font(?:-(?:family|kerning|stretch|style|weight))?|(?:letter|word)-spacing|text-transform)$/;

/** Each letter is another one in another size. */
const CAPITALS = /(?:small|petite)-caps|unicase/;

/** For a paragraph that stays whole. */
export const withoutSlow = (look: Look): Look => (look === 'usual' ? look : 'other');

const looks = new Map<string, Look>();

/** By all that its style says. The value counts only where one can be much slower than the others. */
export function lookOf(element: Element): Look {
	const style = element.getAttribute('style');
	// It sets the direction of each letter.
	if (element.localName === 'bdo') return 'unsure';
	if (!style) return 'usual';
	const known = looks.get(style);
	if (known) return known;
	let look: Look = 'usual';
	for (const declaration of style.split(';')) {
		const [, name, value] = /^\s*([\w-]+)\s*:([^]*)$/.exec(declaration.toLowerCase()) ?? [];
		if (!name || USUAL_STYLES.test(name)) continue;
		if (name === 'white-space' && /^\s*(?:normal|nowrap)\b/.test(value)) continue;
		// By itself, Chromium looks for places in a long word again and again.
		if (name === 'hyphens' && !/auto/.test(value)) continue;
		if (/^font(?:-variant(?:-caps)?)?$/.test(name) && CAPITALS.test(value)) look = 'slow';
		else if (!OTHER_STYLES.test(name)) look = look === 'slow' ? look : 'unsure';
		else if (look === 'usual') look = 'other';
	}
	// Most elements with a style share it with others.
	if (looks.size > 1000) looks.clear();
	looks.set(style, look);
	return look;
}

/** The blocks that `long-lines.ts` makes. */
export const parts = new WeakSet<Node>();

const TURNING = 'bdi, bdo, [dir], [style*="direction" i], [style*="unicode-bidi" i]';
const ORDER = /(?:^|;)\s*unicode-bidi\s*:(?!\s*normal)/i;
const DIRECTION = /(?:^|;)\s*direction\s*:/i;

/**
 * Where something says in which order letters are, other than one direction for a whole block. Each part of such a paragraph could
 * get another direction than all of it, so it stays whole. These are the elements that say so, and the paragraphs that they are in.
 */
export class Turned {
	private readonly all = new Set<Node>();

	constructor(private readonly root: ParentNode & Node) {
		for (const element of root.querySelectorAll(TURNING)) {
			const style = element.getAttribute('style') ?? '';
			const isBlock = BLOCKS.has(element.localName) || LINES.has(element.localName);
			const isOther = !isBlock && (element.matches('bdi, bdo, [dir]') || DIRECTION.test(style));
			if (!isOther && !ORDER.test(style)) continue;
			this.all.add(element);
			let around: Node = element;
			while (around !== root && !isLineBox(around)) around = around.parentNode!;
			this.all.add(around);
		}
	}

	/** What is in no element but the root is a paragraph too, and no other one is in it. */
	has(paragraph: Node): boolean {
		if (paragraph === this.root) return this.all.has(paragraph);
		for (let node: Node | null = paragraph; node && node !== this.root; node = node.parentNode) if (this.all.has(node)) return true;
		return false;
	}

	/** Whether all in that element is such a paragraph. */
	startsAt(element: Node): boolean {
		return this.all.has(element);
	}
}

const isLineBox = (node: Node) => {
	const name = node.nodeName.toLowerCase();
	return !parts.has(node) && (BLOCKS.has(name) || (LINES.has(name) && name !== 'br'));
};

/** Where lines end: only where the text says so, or at the width of the page, or at one that can be much smaller. */
export type Lines = 'as written' | 'wide' | 'narrow';

/** The first letter that has a direction. */
export function directionOfText(text: string): 'ltr' | 'rtl' | null {
	const letter = /\p{L}/u.exec(text)?.[0];
	return letter ? (RTL.test(letter) ? 'rtl' : 'ltr') : null;
}

/** So many letters are in a line of a page, and in one of a narrow column. */
const WIDE_LINE = 80;
const NARROW_LINE = 5;
/** Of a letter of a style that is slow: by itself, and by the square of how many are before it in the paragraph. Small capitals take that long. */
const [ANEW, AGAIN] = [0.03, 1e-6];
/** No word of any language is so long. In a longer one, each letter costs more than the one before. */
const USUAL_WORD = 40;
/** Some scripts have no spaces between the words. */
const USUAL_PHRASE = 500;
/** And no letter has so many marks. */
const USUAL_MARKS = 4;

/**
 * Counts the work of a line, as measured with real text in 18 scripts and with made-up text.
 *
 * Text is little work for each letter. But in Chromium each line that it is broken into goes through all changes of the font
 * in the paragraph, and some letters come from another font than the spaces around them. In WebKit, each word in an alphabet
 * other than Latin goes through all of the text. So a paragraph of 1 MiB takes a quarter of a second in English, and more than
 * half a minute in Russian (WebKit) or Arabic (Chromium).
 */
export class LineCost {
	/** Of the word that goes on: all letters, those of other scripts, those from right to left, and changes between them. */
	private letters = 0;
	private others = 0;
	private rights = 0;
	private turns = 0;
	/** The elements that it goes over. */
	private texts = 0;
	/** On one letter. */
	private marks = 0;
	/** Of all words: letters, changes of the direction and of the font. */
	private allLetters = 0;
	private allTurns = 0;
	private fonts = 0;
	private isRight = false;
	private font = PLAIN;
	/** Letters that Chromium has to place together, as each could be moved nearer to the next one. */
	private chain = 0;
	private wasApart = true;
	/**
	 * What it costs that lines end among them: for each line, Chromium places all of them again. That is nothing in usual text,
	 * and `W W W …` takes half a minute. Without kerning there is none of it, so this is no part of the work.
	 */
	kerning = 0;
	/** Letters that are placed again for each line, whatever they are. */
	private slow = 0;
	/** Letters of other scripts. For each, the browser looks for a font. */
	private readonly seen = new Set<number>();

	endWord() {
		this.letters = 0;
		this.others = 0;
		this.rights = 0;
		this.turns = 0;
		this.texts = 0;
		this.marks = 0;
	}

	/** The line ends there in any case. */
	endChain() {
		this.chain = 0;
		this.wasApart = true;
	}

	/** What comes is laid out for itself. */
	end() {
		this.endWord();
		this.endChain();
		this.slow = 0;
		this.allLetters = 0;
		this.allTurns = 0;
		this.fonts = 0;
	}

	/** The text goes on in another element, and maybe in another font. */
	startText(lines: Lines): number {
		this.font = PLAIN;
		this.fonts += 1;
		this.texts += 1;
		return lines === 'as written' ? 0 : 0.04 * this.texts;
	}

	private link(apart: boolean, width: number) {
		this.chain = apart && this.wasApart ? 0 : this.chain + 1;
		this.wasApart = apart;
		this.kerning += (0.02 / width) * this.chain;
	}

	/** The text goes on in the other direction. */
	turn(): number {
		this.turns += 1;
		this.allTurns += 1;
		return 0.5 + 2.5e-5 * this.turns ** 2 + 5e-4 * this.allTurns;
	}

	/** Adds a stretch of `text`, up to where it is more than `most`. */
	add(text: string, from: number, to: number, most: number, lines: Lines, look: Look = 'usual'): { work: number; end: number } {
		const isWrapped = lines !== 'as written';
		const width = lines === 'narrow' ? NARROW_LINE : WIDE_LINE;
		const plain = 1 / (isWrapped ? WRAPPED : LETTERS);
		/** What a change of the font costs in each line, and what each line costs for all changes before it. */
		const again = isWrapped ? 7.5e-4 / width : 0;
		let work = 0;
		let end = from;
		while (end < to && work <= most) {
			const code = text.codePointAt(end)!;
			const kind = kindOf(code);
			end += code > 0xffff ? 2 : 1;
			this.allLetters += 1;
			if (isWrapped) this.link(look === 'usual' && isApart(code), width);
			if (isWrapped && (look === 'slow' || (look === 'unsure' && isOfOthers(code)))) work += ANEW + (AGAIN / width) * (this.slow += 1) ** 2;
			work += again * this.fonts;
			if (kind === MARK || kind === ACCENT) {
				this.marks += 1;
				this.letters += 1;
				work += 0.25;
				if (this.marks > USUAL_MARKS) work += 1 + 1e-3 * this.marks + (kind === ACCENT ? 8 : 0);
				else if (kind === ACCENT && this.letters > LONG_WORD) work += 8;
				// Of a script from left to right on a letter of one from right to left.
				if (kind === MARK && this.isRight && !RTL.test(String.fromCodePoint(code))) work += this.turn();
				continue;
			}
			this.marks = 0;
			if (code > 0xff && kind !== WIDE) work += 2.6e-6 * this.allLetters;
			const font = fontOf(kind, code);
			if (font !== this.font) {
				this.font = font;
				this.fonts += 1;
				work += 0.3 + again * this.allLetters;
			}
			if ((kind === OTHER || kind === RIGHT || kind === WIDE) && !this.seen.has(code)) {
				this.seen.add(code);
				work += kind === WIDE ? 5 : 10;
			}
			if (kind === SPACE || kind === LINE || kind === WIDE) {
				this.endWord();
				work += kind === LINE ? 10 / LETTERS : kind === WIDE ? 0.1 : code === 9 ? 0.25 : plain;
				continue;
			}
			this.letters += 1;
			if (kind === TURN) {
				work += 8 + this.turn();
				continue;
			}
			if (kind === RIGHT) {
				this.rights += 1;
				work += 0.2 + (this.rights > USUAL_WORD ? 1 + 0.072 * this.rights : 0);
			} else if (kind === OTHER) {
				// A line can end after each emoji.
				this.others = code >= 0x1f000 && code < 0x20000 ? 0 : this.others + 1;
				work += 0.15 + (this.others > USUAL_PHRASE ? 2e-3 * this.others : 0);
			} else {
				work += plain + (isWrapped ? 1.1e-6 * this.letters : 0);
			}
			if ((kind === RIGHT) !== this.isRight) {
				this.isRight = !this.isRight;
				work += this.turn();
			}
		}
		return { work, end };
	}
}

/** Most likely, letters with the same number come from one font. The scripts are 128 letters each, or more. */
function fontOf(kind: number, code: number): number {
	if (kind === WIDE) return code < 0x3400 ? -1 : -2;
	return kind === OTHER || kind === RIGHT ? code >> 7 : PLAIN;
}

/** From here on, letters are not moved nearer to one another: half a second. */
const KERNING = 40_000;
/** All columns of a page may take so much more work: two seconds, for each change of the width too. */
const COLUMNS = 170_000;
/**
 * How many times the work is more in no columns, in some, and in some that are in others. Both browsers lay out what is in
 * columns again and again, to find how high they are. A table in columns is much worse, as WebKit does so for each cell.
 * And where a style leaves little room, each letter can have a line.
 */
export const IN_COLUMNS = { text: [0, 3, 8], tight: [0, 12, 40], table: [0, 25, 30], kerning: [1, 10, 20], line: [1, 8, 40] };
/** What columns with a table cost besides, however small it is, by how many tables are in one another. In columns that are in others, Chromium multiplies them. */
const withTables = (depth: number, isInner: boolean) => (depth === 0 ? 0 : isInner ? 4000 * 1.4 ** depth : 200 + 60 * depth ** 2);
/** Higher than 33 million pixels, which browsers cannot count, Chromium never finds how high columns are. */
const HIGHEST = 20_000_000;
/** No letter is larger in a browser. */
const LARGEST = 10_000;
/** Pixels of an image, at the most. */
const IMAGE = 1000;
const UNITS: Record<string, number> = { px: 1, pt: 1.34, pc: 16, cm: 37.8, mm: 3.78, q: 0.95, in: 96 };
const SIZE = /(?<![\w.])(\d+(?:\.\d+)?|\.\d+)(?:e([+-]?\d+))?(px|r?em|ex|ch|r?lh|%|p[tc]|[cm]m|q|in)?(?![\w.])/gi;

/** `columns: 1` too. */
export const hasColumns = (element: Element) => /(?:^|;)\s*column(?:s|-count)\s*:/i.test(element.getAttribute('style') ?? '');

const isTight = (element: Element) => /(?:width|size|margin|padding|indent|spacing)[\w-]*\s*:/i.test(element.getAttribute('style') ?? '');

type Letters = { size: number; line: number };

/** The letters in an element, and the most that its style makes it higher. It says more than there is, and that is little in any note. */
function heightOf(element: Element, { size, line }: Letters): { letters: Letters; height: number } {
	const { localName: name } = element;
	if (name === 'big') size *= 1.2;
	if (/^(?:h[1-6]|font)$/.test(name)) size = Math.max(size, 60);
	let extra = 0;
	for (const declaration of (element.getAttribute('style') ?? '').split(';')) {
		const [, property, value] = /^\s*([\w-]+)\s*:([^]*)$/.exec(declaration) ?? [];
		if (!property || /color|image|background|family|weight|opacity|column/i.test(property)) continue;
		const isFont = /^font(?:-size)?$/i.test(property);
		const [above, lengths] = [size, [] as number[]];
		for (const [, digits, power = '0', unit = ''] of value.matchAll(SIZE)) {
			const number = +digits * 10 ** +power;
			const kind = unit.toLowerCase();
			if (kind) lengths.push(number * (UNITS[kind] ?? (kind === '%' ? above / 100 : kind.endsWith('lh') ? above * line : above)));
			else if (/^line-height$/i.test(property) || (isFont && value.includes('/') && number <= 10)) line = Math.max(1.5, number);
		}
		const length = Math.max(0, ...lengths);
		if (!isFont) extra += 2 * (/%/.test(value) ? Math.max(length, IMAGE) : length);
		else if (length > 0) size = length;
		else if (/large/i.test(value)) size = Math.max(size * 1.2, 60);
	}
	size = Math.min(size, LARGEST);
	const isImage = /^(?:img|video|audio|svg|picture)$/.test(name);
	return { letters: { size, line }, height: extra + size * line + (isImage ? IMAGE : 0) };
}

/** Counts how much work the elements with columns are, and says which ones a browser cannot do in time. */
class ColumnCost {
	readonly tooSlow: Element[] = [];
	/** Of those that stay. */
	private all = 0;
	/** The outermost one that is open, with those in it. */
	private box: { element: Element; inner: Element[]; one: number; two: number; height: number; tables: number; deepest: number; deepestInner: number } | null = null;
	private open = 0;
	/** In how many elements the text is whose style can leave it little room. */
	private tight = 0;
	private letters: Letters[] = [];

	/** How many the text is in. The app shows no more. */
	get level(): number {
		return Math.min(this.open, 2);
	}

	start(element: Element) {
		const isIt = hasColumns(element);
		if (isIt && !this.box) this.box = { element, inner: [], one: 0, two: 0, height: 0, tables: 0, deepest: 0, deepestInner: 0 };
		else if (isIt) this.box!.inner.push(element);
		if (isIt) this.open += 1;
		if (isIt && this.open === 2) this.box!.deepestInner = this.box!.tables;
		// Also outside, as the size of the letters goes on into it.
		const found = heightOf(element, this.letters.at(-1) ?? { size: 20, line: 1.5 });
		this.letters.push(found.letters);
		if (!this.box) return;
		if (isTight(element)) this.tight += 1;
		this.box.height += found.height;
		if (element.localName !== 'table') return;
		this.box.tables += 1;
		this.box.deepest = Math.max(this.box.deepest, this.box.tables);
		if (this.open > 1) this.box.deepestInner = Math.max(this.box.deepestInner, this.box.tables);
	}

	add(node: Node, work: number) {
		const { box, level } = this;
		if (!box) return;
		if (node instanceof Text) {
			const { size, line } = this.letters.at(-1)!;
			box.height += node.data.replace(/\s+/g, '').length * size * line;
		}
		// Chromium draws it anew for each column.
		const own = node.nodeName.toLowerCase() === 'hr' ? 3 * work : work;
		const kind = box.tables > 0 ? 'table' : this.tight > 0 ? 'tight' : 'text';
		box.one += own * IN_COLUMNS[kind][1];
		box.two += own * IN_COLUMNS[kind][level];
	}

	end(element: Element) {
		this.letters.pop();
		const { box } = this;
		if (!box) return;
		if (isTight(element)) this.tight -= 1;
		if (element.localName === 'table') box.tables -= 1;
		if (!hasColumns(element)) return;
		this.open -= 1;
		if (element !== box.element) {
			if (this.open > 1) return;
			box.two += withTables(box.deepestInner, true);
			return;
		}
		this.box = null;
		box.one += withTables(box.deepest, false);
		box.two += withTables(box.deepest, false);
		if (box.height > HIGHEST || this.all + box.one > COLUMNS) this.tooSlow.push(element, ...box.inner);
		else if (this.all + box.two > COLUMNS) {
			this.tooSlow.push(...box.inner);
			this.all += box.one;
		} else this.all += box.two;
	}
}

/** Goes through what is put into the page, in its order, and says what is too much. */
export class LayoutCost {
	/** Of what is laid out in one go. */
	private block = 0;
	private all = 0;
	private tables = 0;
	private wholes = 0;
	private pres = 0;
	/** Elements that say themselves where lines are broken. */
	private styled = 0;
	/** Elements that say something about each letter. */
	private slow = 0;
	/** Elements whose letters are other ones, and those where each line is slow. */
	private others = 0;
	private anew = 0;
	private unsure = 0;
	/** In how many elements the text is that can make it narrow. */
	private narrow = 0;
	private readonly line = new LineCost();
	/** In how many elements the text is that say something about directions, and how many blocks are open. */
	private turned = 0;
	private boxes = 0;
	private directions: { all: Turned; root: Node } | null = null;
	/** The work of letters that are slow there. It counts for columns only, as the line stays whole. */
	private readonly wholeLine = new LineCost();
	private more = 0;

	/** Of the line that goes on, and the lines that take longer than they may. */
	private inLine = 0;
	private textsInLine = 0;
	private lineStart: Node | null = null;
	/** Of elements with columns that the line is in. */
	private levels = 0;
	readonly long: Node[] = [];
	private readonly columns = new ColumnCost();
	/** See `LineCost`, for the whole page. */
	private kerning = 0;

	/** Elements whose columns take too long. The last ones of the page, and first those that are in others. */
	get tooSlow(): Element[] {
		return this.columns.tooSlow;
	}

	/** Whether the page needs letters that stay where they are, or lines take too long. */
	get hasSlowLetters(): boolean {
		return this.kerning > KERNING;
	}

	/** `refuse` gets what is too large, and throws. */
	constructor(
		private readonly most: number,
		private readonly mostOfAll: number,
		private readonly refuse: (what: 'page' | 'block' | 'table') => never
	) {}

	/**
	 * Counts all that is in `root`, with pauses. The result has the work of those nodes that are more than they look. What
	 * comes in the next call goes on in the same line.
	 */
	async count(root: ParentNode & Node, pause: () => Promise<void>): Promise<Map<Node, number>> {
		this.directions = { all: new Turned(root), root };
		const works = new Map<Node, number>();
		let node: Node | null = root.firstChild;
		for (let count = 1; node; count += 1) {
			if (count % 500 === 0) await pause();
			const usual = node instanceof Text ? 1 + node.length / LETTERS : (HEAVY.get(node.nodeName.toLowerCase()) ?? 1);
			if (node instanceof Element) this.columns.start(node);
			const own = node instanceof Text ? this.text(node) : node instanceof Element ? this.start(node) : 0;
			const added = this.toAdd(node);
			if (own + added > usual) works.set(node, own + added);
			// A block comes into the page in stretches, but a table does not.
			this.all += added;
			this.columns.add(node, own + this.more);
			this.more = 0;
			if (this.tables > 0) this.block += added;
			this.add(own);
			if (node.firstChild) {
				node = node.firstChild;
				continue;
			}
			while (node && node !== root) {
				if (node instanceof Element) {
					this.end(node);
					this.columns.end(node);
				}
				if (node.nextSibling) break;
				node = node.parentNode;
			}
			node = node && node !== root ? node.nextSibling : null;
		}
		return works;
	}

	private add(work: number) {
		this.block += work;
		this.all += work;
		if (this.all > this.mostOfAll) this.refuse('page');
		if (this.block > this.most) this.refuse(this.tables > 0 ? 'table' : 'block');
	}

	/** What it costs to add this to the page, before it is laid out. */
	private toAdd({ nodeName }: Node): number {
		return /^(audio|video)$/i.test(nodeName) ? PLAYER : 0;
	}

	private text(text: Text): number {
		const { data, parentNode } = text;
		// A cell and its text are one, and what is between the rows is nothing.
		const isInCell = !text.previousSibling && /^t[dh]$/i.test(parentNode?.nodeName ?? '');
		const isMore = !isInCell && data !== '\n';
		const isWrapped = this.pres === 0 || this.styled > 0;
		const lines = !isWrapped ? 'as written' : this.narrow >= NARROW ? 'narrow' : 'wide';
		const start = this.line.startText(lines) + (isMore ? 1 : 0);
		const slow = this.slow > 0 ? SLOW * data.length : 0;
		const before = this.line.kerning;
		const levels = this.columns.level;
		const isAnew = this.anew > 0 || (this.unsure > 0 && levels > 0);
		const look = isAnew ? 'slow' : this.unsure > 0 ? 'unsure' : this.others > 0 ? 'other' : 'usual';
		const isTurned = this.boxes === 0 ? !!this.directions?.all.has(this.directions.root) : this.turned > 0;
		const work = start + slow + this.line.add(data, 0, data.length, this.most, lines, isTurned ? withoutSlow(look) : look).work;
		if (isTurned && isAnew && levels > 0) this.more = this.wholeLine.add(data, 0, data.length, Infinity, lines, 'slow').work;
		this.kerning += (this.line.kerning - before) * IN_COLUMNS.kerning[levels];
		this.lineStart ??= text;
		this.levels = Math.max(this.levels, levels);
		this.inLine += work;
		this.textsInLine += 1;
		return work;
	}

	private start(element: Element): number {
		const { localName: name } = element;
		this.newLine(name);
		if (this.directions?.all.startsAt(element)) this.turned += 1;
		if (isLineBox(element)) this.boxes += 1;
		if (name === 'table') this.tables += 1;
		if (WHOLE.has(name) || WIDTHS.has(name)) this.wholes += 1;
		if (name === 'pre') this.pres += 1;
		if (hasBreaks(element)) this.styled += 1;
		if (isSlow(element)) this.slow += 1;
		this.look(element, 1);
		this.narrow += narrowness(element);
		const isCell = name === 'td' || name === 'th';
		const isCheckbox = name === 'input' && element.getAttribute('type') === 'checkbox';
		// In a table, those are less work to lay out than to make.
		let work = isCell || isCheckbox ? 1 : (HEAVY.get(name) ?? 1);
		for (const attribute of SHOWN) {
			const text = element.getAttribute(attribute);
			if (text) work += new LineCost().add(text, 0, text.length, this.most, 'wide').work;
		}
		return work + this.turnsOf(element);
	}

	private end(element: Element) {
		const { localName: name } = element;
		if (this.directions?.all.startsAt(element)) this.turned -= 1;
		if (isLineBox(element)) this.boxes -= 1;
		if (name === 'table') this.tables -= 1;
		if (WHOLE.has(name) || WIDTHS.has(name)) this.wholes -= 1;
		if (name === 'pre') this.pres -= 1;
		if (hasBreaks(element)) this.styled -= 1;
		if (isSlow(element)) this.slow -= 1;
		this.look(element, -1);
		this.narrow -= narrowness(element);
		this.newLine(name);
		this.add(this.turnsOf(element));
	}

	private look(element: Element, by: 1 | -1) {
		const look = lookOf(element);
		if (look === 'slow') this.anew += by;
		else if (look === 'unsure') this.unsure += by;
		else if (look === 'other') this.others += by;
	}

	private newLine(name: string) {
		const isBlock = BLOCKS.has(name);
		if (isBlock && this.tables === 0 && this.wholes === 0) this.block = 0;
		if (name === 'br') {
			this.line.endWord();
			this.line.endChain();
		} else if (isBlock || LINES.has(name)) this.endLine();
	}

	/** Also at the end of all, where no element ends the line. */
	endLine() {
		this.line.end();
		this.wholeLine.end();
		if ((this.inLine > LONG_LINE / IN_COLUMNS.line[this.levels] || this.textsInLine > MANY_TEXTS) && this.lineStart) this.long.push(this.lineStart);
		this.inLine = 0;
		this.textsInLine = 0;
		this.lineStart = null;
		this.levels = 0;
	}

	/** In a line, what has a direction of its own is a change of it. */
	private turnsOf(element: Element): number {
		const { localName: name } = element;
		const isTurn = name === 'bdi' || name === 'bdo' || element.hasAttribute('dir');
		return isTurn && !BLOCKS.has(name) && !LINES.has(name) ? this.line.turn() : 0;
	}
}

function hasBreaks(element: Element): boolean {
	return element.getAttribute('style')?.includes('white-space') ?? false;
}

/** With these, the browser looks at each letter and not at words. What it costs more: */
const SLOW = 0.3;
const isSlow = (element: Element) => /spacing|capitalize/i.test(element.getAttribute('style') ?? '');

/** So many levels of a list leave little of the width. */
export const NARROW = 10;

export function narrowness(element: Element): number {
	const { localName: name } = element;
	if (name === 'td' || name === 'th') return NARROW;
	const style = element.getAttribute('style');
	if (style && /width|margin|padding|size|spacing|indent/.test(style)) return NARROW;
	if (hasColumns(element)) return NARROW;
	return ['blockquote', 'dd', 'fieldset', 'figure', 'menu', 'ol', 'ul'].includes(name) ? 1 : 0;
}
