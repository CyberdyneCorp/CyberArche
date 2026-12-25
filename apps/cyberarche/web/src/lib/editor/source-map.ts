/** The map between a block's stored text and what its editable shows: the raw
 * source while it is edited, else the output of the inline renderer. All offsets
 * are UTF-16 units of the source. */

import { renderCells, type Cell } from './inline';

/** A character on screen, or a whole formula, and the source it came from. */
interface Shown {
	node: Text | Element;
	/** The place in the text node; unused for a formula. */
	offset: number;
	start: number;
	end: number;
}

export type SourceMap = readonly Shown[];

export interface Span {
	start: number;
	end: number;
}

const FORMULA = '.katex, .katex-display, .inline-math-error';

/** The characters and formulas that `node` shows, in order. */
function* shownIn(node: Node): Generator<{ node: Text | Element; offset: number }> {
	for (const child of node.childNodes) {
		if (child instanceof Text) {
			for (let offset = 0; offset < child.data.length; offset++) yield { node: child, offset };
		} else if (child instanceof Element && child.matches(FORMULA)) {
			yield { node: child, offset: 0 };
		} else {
			yield* shownIn(child);
		}
	}
}

type SourceCell = Pick<Cell, 'kind' | 'char' | 'start' | 'end'>;

/** What the source looks like on screen: itself while it is edited. */
function cellsOf(editable: HTMLElement, source: string): SourceCell[] {
	if (editable.textContent !== source || editable.querySelector(FORMULA)) {
		return renderCells(source).filter((cell) => cell.kind !== 'tag');
	}
	return source.split('').map((char, at) => ({ kind: 'text', char, start: at, end: at + 1 }));
}

/** Null when the editable does not show `source`, as while a change arrives. */
export function mapSource(editable: HTMLElement, source: string): SourceMap | null {
	const cells = cellsOf(editable, source);
	const shown = [...shownIn(editable)];
	const matches = shown.every(({ node, offset }, index) => {
		const cell = cells[index];
		return node instanceof Text ? cell?.char === node.data[offset] : cell?.kind === 'math';
	});
	if (!matches || shown.length !== cells.length) return null;
	return shown.map((place, index) => ({
		...place,
		start: cells[index].start,
		end: cells[index].end
	}));
}

/** The DOM range that shows a part of the source; null when none of it is shown. */
export function rangeOf(map: SourceMap, { start, end }: Span): Range | null {
	const first = map.find((shown) => shown.end > start);
	const last = map.findLast((shown) => shown.start < end);
	if (!first || !last || first.start >= end || last.end <= start) return null;
	const range = document.createRange();
	range.setStart(...startPoint(first));
	range.setEnd(...endPoint(last));
	return range;
}

/** The source behind what a DOM range covers. A formula counts as a whole. */
export function spanOf(map: SourceMap, range: Range): Span | null {
	const from = range.cloneRange();
	from.collapse(true);
	const to = range.cloneRange();
	to.collapse(false);
	const first = map.findIndex((shown) => from.comparePoint(...endPoint(shown)) > 0);
	const last = map.findLastIndex((shown) => to.comparePoint(...startPoint(shown)) < 0);
	return first === -1 || last < first ? null : { start: map[first].start, end: map[last].end };
}

function startPoint({ node, offset }: Shown): [Node, number] {
	return node instanceof Text ? [node, offset] : [node.parentNode!, indexInParent(node)];
}

function endPoint({ node, offset }: Shown): [Node, number] {
	return node instanceof Text ? [node, offset + 1] : [node.parentNode!, indexInParent(node) + 1];
}

const indexInParent = (node: Element) => [...node.parentNode!.childNodes].indexOf(node);
