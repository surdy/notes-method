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
/** From here on it takes about two seconds to lay out one line of text, with all that it is broken into. */
const LONG_LINE = 160_000;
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

/** Where lines end: only where the text says so, or at the width of the page, or at one that can be much smaller. */
type Lines = 'as written' | 'wide' | 'narrow';

/** The first letter that has a direction. */
export function directionOfText(text: string): 'ltr' | 'rtl' | null {
	const letter = /\p{L}/u.exec(text)?.[0];
	return letter ? (RTL.test(letter) ? 'rtl' : 'ltr') : null;
}

/** So many letters are in a line of a page, and in one of a narrow column. */
const WIDE_LINE = 80;
const NARROW_LINE = 5;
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

	/** What comes is laid out for itself. */
	end() {
		this.endWord();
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

	/** The text goes on in the other direction. */
	turn(): number {
		this.turns += 1;
		this.allTurns += 1;
		return 0.5 + 2.5e-5 * this.turns ** 2 + 5e-4 * this.allTurns;
	}

	/** Adds a stretch of `text`, up to where it is more than `most`. */
	add(text: string, from: number, to: number, most: number, lines: Lines): { work: number; end: number } {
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
	/** How many nodes the elements that sort them have so far. */
	private readonly sorted = new Map<Element, number>();
	/** In how many elements the text is that can make it narrow. */
	private narrow = 0;
	private readonly line = new LineCost();

	/** Of the line that goes on, and the lines that take longer than they may. */
	private inLine = 0;
	private lineStart: Node | null = null;
	readonly long: Node[] = [];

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
	async count(root: Node, pause: () => Promise<void>): Promise<Map<Node, number>> {
		const works = new Map<Node, number>();
		let node: Node | null = root.firstChild;
		for (let count = 1; node; count += 1) {
			if (count % 500 === 0) await pause();
			const usual = node instanceof Text ? 1 + node.length / LETTERS : (HEAVY.get(node.nodeName.toLowerCase()) ?? 1);
			const own = node instanceof Text ? this.text(node) : node instanceof Element ? this.start(node) : 0;
			const added = this.toAdd(node);
			if (own + added > usual) works.set(node, own + added);
			// A block comes into the page in stretches, but a table does not.
			this.all += added;
			if (this.tables > 0) this.block += added;
			this.add(own);
			if (node.firstChild) {
				node = node.firstChild;
				continue;
			}
			while (node && node !== root) {
				if (node instanceof Element) this.end(node);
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
	private toAdd({ nodeName, parentNode: parent }: Node): number {
		const player = /^(audio|video)$/i.test(nodeName) ? PLAYER : 0;
		if (!(parent instanceof Element) || parent.localName !== 'details') return player;
		// WebKit goes through all that is in it each time.
		const count = this.sorted.get(parent) ?? 0;
		this.sorted.set(parent, count + 1);
		return player + count / 50;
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
		const work = start + slow + this.line.add(data, 0, data.length, this.most, lines).work;
		this.lineStart ??= text;
		this.inLine += work;
		return work;
	}

	private start(element: Element): number {
		const { localName: name } = element;
		this.newLine(name);
		if (name === 'table') this.tables += 1;
		if (WHOLE.has(name) || WIDTHS.has(name)) this.wholes += 1;
		if (name === 'pre') this.pres += 1;
		if (hasBreaks(element)) this.styled += 1;
		if (isSlow(element)) this.slow += 1;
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
		if (name === 'table') this.tables -= 1;
		if (WHOLE.has(name) || WIDTHS.has(name)) this.wholes -= 1;
		if (name === 'pre') this.pres -= 1;
		if (hasBreaks(element)) this.styled -= 1;
		if (isSlow(element)) this.slow -= 1;
		this.narrow -= narrowness(element);
		this.newLine(name);
		this.add(this.turnsOf(element));
	}

	private newLine(name: string) {
		const isBlock = BLOCKS.has(name);
		if (isBlock && this.tables === 0 && this.wholes === 0) this.block = 0;
		if (name === 'br') this.line.endWord();
		else if (isBlock || LINES.has(name)) this.endLine();
	}

	/** Also at the end of all, where no element ends the line. */
	endLine() {
		this.line.end();
		if (this.inLine > LONG_LINE && this.lineStart) this.long.push(this.lineStart);
		this.inLine = 0;
		this.lineStart = null;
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
const NARROW = 10;

function narrowness(element: Element): number {
	const { localName: name } = element;
	if (name === 'td' || name === 'th') return NARROW;
	const style = element.getAttribute('style');
	if (style && /width|margin|padding|size|spacing|indent/.test(style)) return NARROW;
	return ['blockquote', 'dd', 'fieldset', 'figure', 'menu', 'ol', 'ul'].includes(name) ? 1 : 0;
}
