/** DOM Selection helpers for the inline "Ask AI" bubble (inline-ai-selection) and
 * for annotations.
 * Kept out of the component so the offset math stays testable and the view
 * stays simple. */

import { mapSource, spanOf, type Span } from './source-map';

/** A non-empty text selection wholly inside one editable block. */
export interface RawBlockSelection {
	blockId: string;
	start: number;
	end: number;
	/** The editable's current text — equals the stored markdown source only
	 * while the field is in raw-editing mode (the caller must check). */
	text: string;
	/** Bounding rect of the selection, in viewport coordinates. */
	rect: DOMRect;
}

/** Absolute character offset of (node, off) within `el`'s text content. */
function absoluteOffset(el: HTMLElement, node: Node, off: number): number {
	const range = document.createRange();
	range.selectNodeContents(el);
	range.setEnd(node, off);
	return range.toString().length;
}

function closestEditable(node: Node | null): HTMLElement | null {
	const el = node instanceof HTMLElement ? node : (node?.parentElement ?? null);
	return el?.closest<HTMLElement>('.editable') ?? null;
}

/**
 * The current selection if it is a non-empty range wholly inside a single
 * editable block. Collapsed carets and selections that span multiple blocks
 * return null — the inline transform applies to one block's text only.
 */
export function readBlockSelection(): RawBlockSelection | null {
	const selection = window.getSelection();
	if (!selection || selection.isCollapsed || selection.rangeCount === 0) return null;
	const range = selection.getRangeAt(0);
	const editable = closestEditable(range.startContainer);
	// Single-block only: both ends of the selection must sit in the same editable.
	if (!editable || closestEditable(range.endContainer) !== editable) return null;
	const blockId = editable.closest<HTMLElement>('[data-block-id]')?.dataset.blockId;
	if (!blockId) return null;
	const a = absoluteOffset(editable, range.startContainer, range.startOffset);
	const b = absoluteOffset(editable, range.endContainer, range.endOffset);
	const start = Math.min(a, b);
	const end = Math.max(a, b);
	if (start === end) return null;
	return { blockId, start, end, text: editable.textContent ?? '', rect: range.getBoundingClientRect() };
}

export interface SourceSelection extends Span {
	blockId: string;
	/** The block's stored text, which the offsets are for. */
	source: string;
	rect: DOMRect;
}

/** The part of `range` that is inside `element`. */
function within(range: Range, element: Element): Range {
	const part = document.createRange();
	part.selectNodeContents(element);
	if (range.compareBoundaryPoints(Range.START_TO_START, part) > 0) {
		part.setStart(range.startContainer, range.startOffset);
	}
	if (range.compareBoundaryPoints(Range.END_TO_END, part) < 0) {
		part.setEnd(range.endContainer, range.endOffset);
	}
	return part;
}

/** The selection in `root` as a part of one block's stored text, whether the block
 * shows its source or the rendered text. `sourceOf` gives the text of a block, or
 * null when it has none that can be annotated. */
export function readSourceSelection(
	root: HTMLElement,
	sourceOf: (blockId: string) => string | null
): SourceSelection | 'several-blocks' | null {
	const selection = window.getSelection();
	if (!selection || selection.isCollapsed || selection.rangeCount === 0) return null;
	const range = selection.getRangeAt(0);
	// A triple click ends the selection at the start of the next block, so what
	// counts is where text is selected and not where the ends are.
	const parts = [...root.querySelectorAll<HTMLElement>('.editable')]
		.filter((editable) => range.intersectsNode(editable))
		.map((editable) => ({ editable, part: within(range, editable) }))
		.filter(({ part }) => part.toString().trim() !== '');
	if (parts.length > 1) return 'several-blocks';
	if (parts.length === 0) return null;
	const [{ editable, part }] = parts;
	const blockId = editable.closest<HTMLElement>('[data-block-id]')?.dataset.blockId;
	const source = blockId ? sourceOf(blockId) : null;
	const map = source === null ? null : mapSource(editable, source);
	const span = map && spanOf(map, part);
	if (!blockId || source === null || !span) return null;
	return { blockId, source, ...span, rect: part.getBoundingClientRect() };
}
