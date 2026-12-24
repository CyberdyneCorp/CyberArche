import { afterEach, beforeAll, describe, expect, it } from 'vitest';

import { renderInline } from './inline';
import { readSourceSelection } from './selection';
import { mapSource, rangeOf, spanOf } from './source-map';

/** An editable as `EditableText` shows it. */
function show(source: string, raw = false): HTMLElement {
	const element = document.createElement('div');
	element.className = 'editable';
	if (raw) element.textContent = source;
	else element.innerHTML = renderInline(source, (title) => `/d/${title}`);
	document.body.append(element);
	return element;
}

const spanIn = (source: string, part: string) => {
	const start = source.indexOf(part);
	return { start, end: start + part.length };
};

afterEach(() => document.body.replaceChildren());

describe('source map', () => {
	it.each([
		['plain text', 'one two three', 'two', 'two'],
		['bold', 'some **bold** text', 'bold', 'bold'],
		['across markup', 'some **bold** text', 'me **bold** te', 'me bold te'],
		['emphasis in emphasis', '**a _b_ c** d', 'b_ c** d', 'b c d'],
		['code', 'run `x < 1 && y` now', '< 1 &&', '< 1 &&'],
		['a page link', 'see [[ My page ]] now', 'page ]] now', 'page now'],
		['a web link', 'a [good *site*](https://x.test) b', 'site', 'site'],
		['an unsafe link, shown as text', 'a [x](javascript:1) b', '[x](javascript:1)', '[x](javascript:1)'],
		['a literal dollar', 'costs \\$5 today', '\\$5', '$5'],
		['emoji', '😀 **😀b** c😀', '😀b** c', '😀b c'],
		['combining characters', 'cafe\u0301 *e\u0301te\u0301*', 'e\u0301te', 'e\u0301te'],
		['a line break', 'one\r\ntwo', 'e\r\nt', 'e\r\nt']
	])('finds %s in the rendered text and back', (_, source, part, shown) => {
		const map = mapSource(show(source), source)!;
		const span = spanIn(source, part);
		const range = rangeOf(map, span)!;
		expect(range.toString()).toBe(shown);
		const back = spanOf(map, range)!;
		// Markup at the ends is not shown, so it cannot be part of a selection.
		expect(rangeOf(map, back)!.toString()).toBe(shown);
		expect(back.start).toBeGreaterThanOrEqual(span.start);
		expect(back.end).toBeLessThanOrEqual(span.end);
	});

	it.each([
		['inline', 'so $x^2$ holds', '$x^2$'],
		['display', 'so $$x^2$$ holds', '$$x^2$$'],
		['TeX inline', 'so \\( x^2 \\) holds', '\\( x^2 \\)'],
		['TeX display', 'so \\[x^2\\] holds', '\\[x^2\\]'],
		['invalid', 'so $\\frac{$ holds', '$\\frac{$']
	])('takes a formula as a whole: %s', (_, source, formula) => {
		const element = show(source);
		const map = mapSource(element, source)!;
		const inside = rangeOf(map, { start: source.indexOf('x') + 1, end: source.indexOf('x') + 2 });
		if (source.includes('x')) expect(inside!.cloneContents().children).toHaveLength(1);
		const range = document.createRange();
		range.selectNodeContents(element.querySelector('.katex, .inline-math-error')!.firstChild!);
		expect(spanOf(map, range)).toEqual(spanIn(source, formula));

		range.setStart(element.firstChild!, 0);
		range.setEnd(element.lastChild!, 6);
		expect(spanOf(map, range)).toEqual({ start: 0, end: source.length });
	});

	it('maps the raw source one to one while the block is edited', () => {
		const source = 'some **bold** text';
		const map = mapSource(show(source, true), source)!;
		expect(rangeOf(map, spanIn(source, '**bold**'))!.toString()).toBe('**bold**');
	});

	it('has nothing to show for markup alone, or outside the text', () => {
		const map = mapSource(show('some **bold**'), 'some **bold**')!;
		expect(rangeOf(map, { start: 5, end: 7 })).toBeNull();
		expect(rangeOf(map, { start: 50, end: 60 })).toBeNull();
		expect(mapSource(show(''), '')).toEqual([]);
	});

	it('refuses an editable that shows another text', () => {
		expect(mapSource(show('some **old** text'), 'some **new** text')).toBeNull();
		expect(mapSource(show('some old', true), 'some old text')).toBeNull();
		expect(mapSource(show('a $x$'), 'a b')).toBeNull();
	});
});

describe('readSourceSelection', () => {
	const texts: Record<string, string> = { b1: 'some **bold** text', b2: 'second' };
	const sourceOf = (id: string) => texts[id] ?? null;
	let root: HTMLElement;

	beforeAll(() => {
		Range.prototype.getBoundingClientRect = () => new DOMRect(1, 2, 3, 4);
	});

	function open(...ids: string[]) {
		root = document.createElement('div');
		for (const id of ids) {
			const row = document.createElement('div');
			row.dataset.blockId = id;
			const gutter = document.createElement('button');
			gutter.textContent = '💬';
			row.append(gutter, show(texts[id] ?? 'a cell'));
			root.append(row);
		}
		document.body.append(root);
		return [...root.querySelectorAll('.editable')];
	}
	const select = (from: Node, start: number, to: Node, end: number) =>
		window.getSelection()!.setBaseAndExtent(from, start, to, end);

	it('gives the source of a selection in rendered text, made in either direction', () => {
		const [first] = open('b1');
		const bold = first.querySelector('strong')!.firstChild!;
		select(first.lastChild!, 3, bold, 1);
		expect(readSourceSelection(root, sourceOf)).toMatchObject({
			blockId: 'b1',
			source: texts.b1,
			start: 8,
			end: 16
		});
	});

	it('accepts a triple click, which ends in the next block', () => {
		const [first, second] = open('b1', 'b2');
		select(first.firstChild!, 0, second, 0);
		expect(readSourceSelection(root, sourceOf)).toMatchObject({ blockId: 'b1', start: 0, end: 18 });
	});

	it('tells when the selection has text of several blocks', () => {
		const [first, second] = open('b1', 'b2');
		select(first.firstChild!, 0, second.firstChild!, 2);
		expect(readSourceSelection(root, sourceOf)).toBe('several-blocks');
	});

	it('ignores a caret, blank text, a block without text, and what is outside', () => {
		const [first, cell] = open('b1', 'table');
		const nothing = (from: Node, start: number, to: Node, end: number) => {
			select(from, start, to, end);
			expect(readSourceSelection(root, sourceOf)).toBeNull();
		};
		nothing(first.firstChild!, 2, first.firstChild!, 2);
		nothing(first.firstChild!, 4, first.firstChild!, 5);
		nothing(cell.firstChild!, 0, cell.firstChild!, 4);
		const outside = show('elsewhere');
		nothing(outside.firstChild!, 0, outside.firstChild!, 4);
		window.getSelection()!.removeAllRanges();
		expect(readSourceSelection(root, sourceOf)).toBeNull();
	});
});
