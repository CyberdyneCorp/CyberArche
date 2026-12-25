/** Inline rich renderer (block-editor spec): turns a stored source string into
 * display HTML — inline math `$…$`, `**bold**`, `*italic*`/`_italic_`, inline
 * `` `code` ``, and `~~strikethrough~~`. Used by
 * paragraph/heading text and table cells when they are NOT being edited; the
 * raw source is shown for editing and stored verbatim, so this is display-only
 * and never mutates content.
 *
 * Order matters: escape first (so user text can never inject HTML), then math
 * (KaTeX emits its own trusted markup), then emphasis on the remaining text. */

import katex from 'katex';

function escapeHtml(text: string): string {
	return text
		.replace(/&/g, '&amp;')
		.replace(/</g, '&lt;')
		.replace(/>/g, '&gt;');
}

function renderMath(source: string, displayMode: boolean): string {
	try {
		return katex.renderToString(source, { displayMode, throwOnError: true });
	} catch (error) {
		// escapeAttr (not escapeHtml) for the title: the KaTeX message echoes the
		// raw source, and an unescaped " would break out of the attribute
		// (security audit F-014).
		const message = escapeAttr(error instanceof Error ? error.message : 'invalid math');
		// Non-destructive: show the raw source flagged, never drop it.
		const fence = displayMode ? '$$' : '$';
		return `<span class="inline-math-error" title="${message}">${fence}${escapeHtml(source)}${fence}</span>`;
	}
}

/** A piece of the rendered output and the source it came from. Rendering works on
 * these instead of strings, so that a place in the display can be found in the
 * source and the other way round (see `source-map.ts`). */
export interface Cell {
	/** Text is one UTF-16 unit, a formula is a whole, and a tag shows nothing. */
	kind: 'text' | 'math' | 'tag';
	/** The unit itself for text, else a stand-in that is no marker. */
	char: string;
	html: string;
	/** The part of the source, in UTF-16 units. Without meaning for a tag. */
	start: number;
	end: number;
}

const STAND_IN = '\uFFFC';

const tag = (html: string): Cell => ({ kind: 'tag', char: STAND_IN, html, start: 0, end: 0 });

function textCells(text: string): Cell[] {
	return text.split('').map((char, index) => ({
		kind: 'text',
		char,
		// The HTML parser would turn a bare carriage return into a newline.
		html: char === '\r' ? '&#13;' : escapeHtml(char),
		start: index,
		end: index + 1
	}));
}

const plain = (cells: Cell[]) => cells.map((cell) => cell.char).join('');

/** Like `String.replaceAll`: `build` makes the new cells from those that match. */
function replaceCells(
	cells: Cell[],
	pattern: RegExp,
	build: (match: RegExpExecArray, matched: Cell[]) => Cell[]
): Cell[] {
	const parts: Cell[][] = [];
	let from = 0;
	for (const match of plain(cells).matchAll(pattern)) {
		const to = match.index + match[0].length;
		parts.push(cells.slice(from, match.index), build(match, cells.slice(match.index, to)));
		from = to;
	}
	parts.push(cells.slice(from));
	return parts.flat();
}

function trimCells(cells: Cell[]): Cell[] {
	const text = plain(cells);
	const start = text.length - text.trimStart().length;
	return cells.slice(start, start + text.trim().length);
}

/** Groups: what comes before the first marker, and the text between the markers.
 * Inline code is rendered first. */
const EMPHASIS: [RegExp, string][] = [
	[/()`([^`]+)`/g, 'code'],
	[/()~~([^~]+)~~/g, 'del'],
	[/()\*\*([^*]+)\*\*/g, 'strong'],
	[/(^|[^*])\*([^*]+)\*(?!\*)/g, 'em'],
	[/(^|[^_])_([^_]+)_(?!_)/g, 'em']
];

function renderEmphasis(cells: Cell[]): Cell[] {
	return EMPHASIS.reduce(
		(current, [pattern, name]) =>
			replaceCells(current, pattern, ([whole, lead, body], matched) => {
				const marker = (whole.length - lead.length - body.length) / 2;
				const from = lead.length + marker;
				return [
					...matched.slice(0, lead.length),
					tag(`<${name}>`),
					...matched.slice(from, from + body.length),
					tag(`</${name}>`)
				];
			}),
		cells
	);
}

function escapeAttr(text: string): string {
	return escapeHtml(text).replace(/"/g, '&quot;');
}

/** Resolve a wikilink title to an href, or null if no document matches. */
export type LinkResolver = (title: string) => string | null;

/** Only http(s)/mailto external links are rendered; anything else (javascript:,
 * data:, …) falls back to text so a cell can never inject a dangerous href. */
function safeHref(url: string): string | null {
	return /^(https?:\/\/|mailto:)/i.test(url.trim()) ? url.trim() : null;
}

const LINK = /\[\[[^[\]]+\]\]|\[[^\][]+\]\([^\s()]+\)/g;

/** Render a plain-text segment: `[[Title]]` wikilinks and `[label](url)`
 * external links become links; the rest gets HTML-escaped emphasis. */
function renderTextSegment(cells: Cell[], resolve?: LinkResolver): Cell[] {
	const parts: Cell[][] = [];
	let from = 0;
	for (const match of plain(cells).matchAll(LINK)) {
		const to = match.index + match[0].length;
		parts.push(renderEmphasis(cells.slice(from, match.index)));
		parts.push(renderLink(cells.slice(match.index, to), resolve));
		from = to;
	}
	parts.push(renderEmphasis(cells.slice(from)));
	return parts.flat();
}

function renderLink(cells: Cell[], resolve?: LinkResolver): Cell[] {
	const text = plain(cells);
	if (text.startsWith('[[')) {
		const label = trimCells(cells.slice(2, -2));
		const title = plain(label);
		const href = resolve?.(title) ?? null;
		const attr = `data-wikilink="${escapeAttr(title)}" contenteditable="false"`;
		return href
			? [tag(`<a class="wikilink" href="${escapeAttr(href)}" ${attr}>`), ...label, tag('</a>')]
			: [tag(`<span class="wikilink broken" ${attr}>`), ...label, tag('</span>')];
	}
	const labelEnd = text.indexOf('](');
	const href = safeHref(text.slice(labelEnd + 2, -1));
	if (!href) return renderEmphasis(cells);
	return [
		tag(`<a class="ext-link" href="${escapeAttr(href)}" target="_blank" rel="noopener noreferrer">`),
		...renderEmphasis(trimCells(cells.slice(1, labelEnd))),
		tag('</a>')
	];
}

/** Render `text` to cells. `$` is the math delimiter; `\$` is a literal.
 * TeX `\(…\)` and `\[…\]` delimiters are accepted too. `[[Title]]` renders as a
 * wikilink via `resolve`. */
export function renderCells(text: string, resolve?: LinkResolver): Cell[] {
	const cells = normalizeTexDelimiters(textCells(text));
	const rendered = tokenizeMath(plain(cells)).flatMap(({ type, from, to, value }) => {
		if (type === 'text') return renderTextSegment(cells.slice(from, to), resolve);
		const html = renderMath(value, type === 'display');
		const { start } = cells[from];
		return [{ kind: 'math' as const, char: STAND_IN, html, start, end: cells[to - 1].end }];
	});
	return unescapeDollars(rendered);
}

/** Render `text` to display HTML; see `renderCells`. */
export function renderInline(text: string, resolve?: LinkResolver): string {
	return renderCells(text, resolve)
		.map((cell) => cell.html)
		.join('');
}

function unescapeDollars(cells: Cell[]): Cell[] {
	const shown = replaceCells(cells, /\\\$/g, (_, [slash, dollar]) => [
		{ ...dollar, start: slash.start }
	]);
	return shown.map((cell) =>
		cell.kind === 'text' ? cell : { ...cell, html: cell.html.replace(/\\\$/g, '$') }
	);
}

/** Rewrite TeX delimiters so one tokenizer handles every form: `\(…\)` → inline
 * `$…$`, `\[…\]` → display `$$…$$`. */
function normalizeTexDelimiters(cells: Cell[]): Cell[] {
	const dollar = (cell: Cell, end = cell.end): Cell => ({ ...cell, char: '$', html: '$', end });
	const display = replaceCells(cells, /\\\[(.+?)\\\]/gs, (_, matched) => [
		...matched.slice(0, 2).map((cell) => dollar(cell)),
		...trimCells(matched.slice(2, -2)),
		...matched.slice(-2).map((cell) => dollar(cell))
	]);
	return replaceCells(display, /\\\((.+?)\\\)/gs, (_, matched) => {
		const [open, close] = [matched.slice(0, 2), matched.slice(-2)];
		return [
			dollar(open[0], open[1].end),
			...trimCells(matched.slice(2, -2)),
			dollar(close[0], close[1].end)
		];
	});
}

interface MathToken {
	type: 'text' | 'inline' | 'display';
	/** The formula without its delimiters, or the text. */
	value: string;
	/** Where the token is, delimiters included. */
	from: number;
	to: number;
}

/** Split text into plain / inline `$…$` / display `$$…$$` segments. A `$`
 * preceded by a backslash is literal; an unclosed delimiter folds back into
 * text. `$$` is matched before `$`, so display math is not read as two empty
 * inline spans (the bug that showed `$$\nabla$$` as raw source). */
function tokenizeMath(text: string): MathToken[] {
	const tokens: MathToken[] = [];
	let textFrom = 0;
	let i = 0;
	const flush = () => {
		if (textFrom === i) return;
		tokens.push({ type: 'text', value: text.slice(textFrom, i), from: textFrom, to: i });
	};
	while (i < text.length) {
		const math = mathAt(text, i);
		if (!math) {
			i++;
			continue;
		}
		flush();
		tokens.push(math);
		i = textFrom = math.to;
	}
	flush();
	return tokens;
}

function mathAt(text: string, from: number): MathToken | null {
	if (text[from] !== '$' || text[from - 1] === '\\') return null;
	if (text[from + 1] === '$') {
		const end = text.indexOf('$$', from + 2);
		if (end === -1) return null;
		return { type: 'display', value: text.slice(from + 2, end).trim(), from, to: end + 2 };
	}
	const end = findInlineClose(text, from + 1);
	if (end === -1) return null;
	return { type: 'inline', value: text.slice(from + 1, end), from, to: end + 1 };
}

function findInlineClose(text: string, from: number): number {
	for (let j = from; j < text.length; j++) {
		if (text[j] === '$' && text[j - 1] !== '\\') return j;
	}
	return -1;
}
