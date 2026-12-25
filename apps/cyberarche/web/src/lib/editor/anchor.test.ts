import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';

import { makeAnchor, resolveAnchor } from './anchor';

const CONTEXT_BEFORE = 'x'.repeat(40);

/** An anchor for `quote` in `text`; `nth` picks a repeated one. */
function anchorOn(text: string, quote: string, nth = 0) {
	let start = text.indexOf(quote);
	for (let left = nth; left > 0; left--) start = text.indexOf(quote, start + 1);
	return makeAnchor('b1', text, start, start + quote.length);
}

/** Where the anchor is in `blocks`, with the block split at the highlight. */
function find(anchor: ReturnType<typeof makeAnchor>, blocks: Record<string, string>) {
	const place = resolveAnchor(anchor, new Map(Object.entries(blocks)));
	if (!place) return null;
	const text = blocks[place.blockId];
	const shown = `${text.slice(0, place.start)}[${text.slice(place.start, place.end)}]${text.slice(place.end)}`;
	return `${place.blockId}: ${shown}${place.changed ? ' (changed)' : ''}`;
}

describe('makeAnchor', () => {
	it('counts code points and records 32 of them on each side', () => {
		const text = `${'😀'.repeat(40)}word${'é'.repeat(40)}`;
		expect(makeAnchor('b1', text, 80, 84)).toEqual({
			block_id: 'b1',
			start: 40,
			end: 44,
			quote: 'word',
			prefix: '😀'.repeat(32),
			suffix: 'é'.repeat(32)
		});
	});

	it('never cuts a character in half', () => {
		const anchor = makeAnchor('b1', 'a😀b😀c', 2, 5);
		expect(anchor).toMatchObject({ quote: '😀b😀', start: 1, end: 4, prefix: 'a', suffix: 'c' });
	});

	it('keeps combining characters as separate code points, like the server', () => {
		expect(makeAnchor('b1', 'e\u0301a', 2, 3)).toMatchObject({ start: 2, end: 3, prefix: 'e\u0301' });
	});
});

describe('resolveAnchor', () => {
	const text = 'The quick brown fox jumps over the lazy dog';
	const fox = anchorOn(text, 'brown fox');
	const go = 'go left, go right, go left again';

	it.each([
		['unchanged', fox, { b1: text }, 'b1: The quick [brown fox] jumps over the lazy dog'],
		['typing before it', fox, { b1: `Look! ${text}` }, 'b1: Look! The quick [brown fox] jumps over the lazy dog'],
		['an emoji before it', fox, { b1: `😀${text}` }, 'b1: 😀The quick [brown fox] jumps over the lazy dog'],
		['typing after it', fox, { b1: `${text}!` }, 'b1: The quick [brown fox] jumps over the lazy dog!'],
		['typing next to it', fox, { b1: text.replace('fox', 'foxes') }, 'b1: The quick [brown fox]es jumps over the lazy dog'],
		['a word inside it corrected', fox, { b1: text.replace('brown', 'red') }, 'b1: The quick [red fox] jumps over the lazy dog (changed)'],
		['replaced by a much longer text', fox, { b1: text.replace('brown fox', 'cat that was not brown at all') }, null],
		['deleted', fox, { b1: text.replace('brown fox', '') }, null],
		['the block deleted', fox, { b2: 'Something else' }, null],
		['the block emptied', fox, { b1: '' }, null],
		['split before it', fox, { b1: 'The quick ', b2: 'brown fox jumps over the lazy dog' }, 'b2: [brown fox] jumps over the lazy dog'],
		['split further before it', fox, { b1: 'The ', b2: 'quick brown fox jumps over the lazy dog' }, 'b2: quick [brown fox] jumps over the lazy dog'],
		['split on both sides', fox, { b1: 'The quick ', b2: 'brown fox', b3: ' jumps over the lazy dog' }, 'b2: [brown fox]'],
		['split inside it', fox, { b1: 'The quick brown', b2: ' fox jumps over the lazy dog' }, null],
		['joined to the block above', fox, { b0: `Before. ${text}` }, 'b0: Before. The quick [brown fox] jumps over the lazy dog'],
		['the block moved', fox, { b2: 'other', b1: text }, 'b1: The quick [brown fox] jumps over the lazy dog'],
		['the same words elsewhere, among others', fox, { b2: 'a brown fox sleeps' }, null],
		['two other blocks that match', fox, { b2: text, b3: text }, null],
		['a copy of the block, while its own text changes', fox, { b1: text.replace('brown', 'red'), b2: text }, 'b1: The quick [red fox] jumps over the lazy dog (changed)']
	])('%s', (_, anchor, blocks, expected) => {
		expect(find(anchor, blocks as unknown as Record<string, string>)).toBe(expected);
	});

	it.each([
		['the first', 0, 'b1: Now [go left], go right, go left again'],
		['the second', 1, 'b1: Now go left, go right, [go left] again']
	])('keeps %s of repeated words when text is typed before both', (_, nth, expected) => {
		expect(find(anchorOn(go, 'go left', nth), { b1: `Now ${go}` })).toBe(expected);
	});

	it('does not jump to repeated words that come to the recorded place', () => {
		// "ab" was at 6 and the inserted text brings the first one exactly there.
		const anchor = anchorOn('ab cd ab ef', 'ab', 1);
		expect(find(anchor, { b1: 'xyzxy ab cd ab ef' })).toBe('b1: xyzxy ab cd [ab] ef');
		expect(find(anchor, { b1: '123456ab cd ab ef' })).toBe('b1: 123456ab cd [ab] ef');
	});

	describe('repeated words of which the selected ones are gone', () => {
		// Regression: the highlight jumped to the others and was shown as unchanged.
		const late = 'The plan is late. We need the plan today.';
		const second = anchorOn(late, 'plan', 1);
		const FAR = 'The plan is late, as everyone in the whole team knows by now. We need the plan today.';

		it.each([
			['split before them', second, { b1: 'The plan is late. ', b2: 'We need the plan today.' }, 'b2: We need the [plan] today.'],
			['deleted', second, { b1: 'The plan is late. We need the  today.' }, null],
			['deleted with their sentence', second, { b1: 'The plan is late.' }, null],
			['corrected', second, { b1: 'The plan is late. We need the draft today.' }, 'b1: The plan is late. We need the [draft] today. (changed)'],
			['deleted, the others far away', anchorOn(FAR, 'plan', 1), { b1: FAR.replace('We need the plan today.', '') }, null],
			['deleted, with only a full stop after both', anchorOn('We plan. The plan.', 'plan', 1), { b1: 'We plan. The .' }, null],
			['still there, the text before them changed', second, { b1: 'The plan is late. I want a plan today.' }, 'b1: The plan is late. I want a [plan] today.'],
			['still there, the text after them changed', anchorOn('go A, go B', 'go', 1), { b1: 'go A, go C' }, 'b1: go A, [go] C']
		])('%s', (_, anchor, blocks, expected) => {
			expect(find(anchor, blocks as unknown as Record<string, string>)).toBe(expected);
		});
	});

	it('keeps the only such words in a short block when all around them changes', () => {
		expect(find(anchorOn('Buy milk.', 'milk'), { b1: 'Get milk today' })).toBe('b1: Get [milk] today');
	});

	describe('a block that is highlighted as a whole', () => {
		const whole = anchorOn('Budget', 'Budget');
		const other = 'The Budget for 2025 was cut';
		it.each([
			// Regression: the highlight went to the same word in another block.
			['deleted', { b2: other }, null],
			['retyped', { b1: 'Costs', b2: other }, null],
			['deleted, another block starts with it', { b2: 'Budget for 2025' }, null],
			['retyped, another block is the same', { b1: 'Costs', b2: 'Budget' }, null],
			['joined to the block above', { b0: 'Our Budget' }, 'b0: Our [Budget]'],
			['pushed down by a new line before it', { b1: '', b2: 'Budget' }, 'b2: [Budget]'],
			['continued', { b1: other }, 'b1: The [Budget] for 2025 was cut']
		])('%s', (_, blocks, expected) => {
			expect(find(whole, blocks as unknown as Record<string, string>)).toBe(expected);
		});

		it('follows a split when hardly any text is beside it', () => {
			const milk = anchorOn('Buy milk.', 'milk');
			expect(find(milk, { b1: 'Buy ', b2: 'milk.' })).toBe('b2: [milk].');
			expect(find(milk, { b1: 'Buy ', b2: 'milk. And more' })).toBeNull();
			expect(find(milk, { b1: 'Nothing', b2: 'milk.' })).toBeNull();
		});
	});

	it('takes the nearest when the surroundings say nothing', () => {
		const same = `${CONTEXT_BEFORE}a${CONTEXT_BEFORE}`;
		const anchor = makeAnchor('b1', `${same}${same}`, 121, 122);
		expect(resolveAnchor(anchor, new Map([['b1', `x${same}${same}`]]))?.start).toBe(122);
	});

	it('finds changed text at the edges of the block', () => {
		expect(find(anchorOn(text, 'The quick'), { b1: text.replace('quick', 'slow') })).toBe(
			'b1: [The slow] brown fox jumps over the lazy dog (changed)'
		);
		expect(find(anchorOn(text, 'lazy dog'), { b1: text.replace('dog', 'cat') })).toBe(
			'b1: The quick brown fox jumps over the [lazy cat] (changed)'
		);
	});

	it('follows a correction in a block that is highlighted as a whole, not a new text', () => {
		const whole = anchorOn(text, text);
		const corrected = text.replace('quick', 'slow');
		expect(find(whole, { b1: corrected })).toBe(`b1: [${corrected}] (changed)`);
		expect(find(whole, { b1: 'Something that has nothing to do with it' })).toBeNull();
		expect(find(whole, { b1: '' })).toBeNull();
	});

	it('attaches again after undo, and after a version is restored', () => {
		const doc = new Y.Doc();
		const texts = doc.getMap<string>('texts');
		texts.set('b1', text);
		const version = Y.encodeStateAsUpdate(doc);
		const undo = new Y.UndoManager(texts);
		const place = (map: Y.Map<string>) => resolveAnchor(fox, new Map(map.entries()));

		texts.set('b1', 'All of it was replaced');
		expect(place(texts)).toBeNull();
		undo.undo();
		expect(place(texts)).toMatchObject({ start: 10, end: 19, changed: false });

		texts.delete('b1');
		expect(place(texts)).toBeNull();
		const restored = new Y.Doc();
		Y.applyUpdate(restored, version);
		expect(place(restored.getMap('texts'))).toMatchObject({ start: 10, end: 19 });
	});

	it('leaves the anchor as it was recorded', () => {
		const before = structuredClone(fox);
		find(fox, { b1: text.replace('brown', 'red') });
		expect(fox).toEqual(before);
	});
});
