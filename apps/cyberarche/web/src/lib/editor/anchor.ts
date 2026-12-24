/** Anchors of annotations (annotations spec): recording a selection, and finding
 * its text again after edits. Pure functions that write nothing.
 *
 * Anchors count Unicode code points, so that the server agrees; everything else
 * here counts UTF-16 units, as the DOM and JavaScript strings do. */

import type { Anchor } from '$lib/api/annotations';

export const MAX_QUOTE = 1000;
const CONTEXT = 32;
/** Agreeing with this many recorded units next to a place shows that it is the one,
 * and so does a whole side that is shorter, unless it is hardly any text. */
const ENOUGH = 8;
const HARDLY_ANY = 3;

/** Where an annotation is shown, in UTF-16 units of the block's text. */
export interface Place {
	blockId: string;
	start: number;
	end: number;
	/** The text there is not the one that was selected. */
	changed: boolean;
}

export const codePoints = (text: string) => [...text];

function utf16Index(text: string, codePoint: number): number {
	let index = 0;
	for (let left = codePoint; left > 0 && index < text.length; left--) {
		index += text.codePointAt(index)! > 0xffff ? 2 : 1;
	}
	return index;
}

const splitsCharacter = (text: string, index: number) =>
	index > 0 && text.codePointAt(index - 1)! > 0xffff;

/** The anchor for the units `[from, to)` of a block's text. */
export function makeAnchor(blockId: string, text: string, from: number, to: number): Anchor {
	const at = splitsCharacter(text, from) ? from - 1 : from;
	const until = splitsCharacter(text, to) ? to + 1 : to;
	const before = codePoints(text.slice(0, at));
	const quote = codePoints(text.slice(at, until));
	return {
		block_id: blockId,
		start: before.length,
		end: before.length + quote.length,
		quote: quote.join(''),
		prefix: before.slice(-CONTEXT).join(''),
		suffix: codePoints(text.slice(until)).slice(0, CONTEXT).join('')
	};
}

/** Where the anchored text is now, given the text of every block that has one.
 * Null when it is detached. */
export function resolveAnchor(anchor: Anchor, texts: ReadonlyMap<string, string>): Place | null {
	const text = texts.get(anchor.block_id);
	if (text !== undefined) {
		const start = findQuote(anchor, text);
		if (start !== null) return placeOfQuote(anchor, anchor.block_id, start);
		const changed = findChangedText(anchor, text);
		if (changed) return { blockId: anchor.block_id, ...changed, changed: true };
	}
	return findInOtherBlock(anchor, texts);
}

function placeOfQuote(anchor: Anchor, blockId: string, start: number): Place {
	return { blockId, start, end: start + anchor.quote.length, changed: false };
}

function occurrences(text: string, part: string): number[] {
	const found: number[] = [];
	for (let at = text.indexOf(part); at !== -1; at = text.indexOf(part, at + 1)) found.push(at);
	return found;
}

/** The occurrence with the most matching surroundings, then the nearest one, if
 * there is reason to think that it is the one that was selected. */
function findQuote(anchor: Anchor, text: string): number | null {
	const recorded = utf16Index(text, anchor.start);
	const ranked = occurrences(text, anchor.quote).map((start) => {
		const { before, after } = matchingContext(anchor, text, start);
		return { start, score: before + after, distance: Math.abs(start - recorded) };
	});
	ranked.sort((a, b) => b.score - a.score || a.distance - b.distance);
	return ranked.find(({ start }) => isSelected(anchor, text, start))?.start ?? null;
}

/** Whether an occurrence in the block can be the selected one. The same words can
 * also be elsewhere in the block, and stay when the selected ones are deleted. */
function isSelected(anchor: Anchor, text: string, start: number): boolean {
	const { quote, prefix, suffix } = anchor;
	const { before, after } = matchingContext(anchor, text, start);
	if (before === prefix.length && after === suffix.length) return true;
	if (hasEvidence(anchor, text, start)) return true;
	if (prefix.includes(quote) || suffix.includes(quote)) return false;
	return recordsWholeBlock(anchor) || surroundingsMatch(anchor, text, start);
}

const recordsWholeBlock = ({ prefix, suffix }: Anchor) =>
	[prefix, suffix].every((side) => codePoints(side).length < CONTEXT);

/** Whether the recorded text on one side is there, or enough of it. */
function hasEvidence(anchor: Anchor, text: string, start: number): boolean {
	const { before, after } = matchingContext(anchor, text, start);
	const enough = (count: number, side: string) =>
		count >= Math.min(ENOUGH, Math.max(HARDLY_ANY, side.length));
	return enough(before, anchor.prefix) || enough(after, anchor.suffix);
}

/** How many units next to a place agree with the recorded surroundings. */
function matchingContext({ quote, prefix, suffix }: Anchor, text: string, start: number) {
	return {
		before: sharedEnd(prefix, text.slice(0, start)),
		after: sharedStart(suffix, text.slice(start + quote.length))
	};
}

function sharedStart(a: string, b: string): number {
	const limit = Math.min(a.length, b.length);
	let count = 0;
	while (count < limit && a[count] === b[count]) count++;
	return count;
}

function sharedEnd(a: string, b: string): number {
	const limit = Math.min(a.length, b.length);
	let count = 0;
	while (count < limit && a.at(-1 - count) === b.at(-1 - count)) count++;
	return count;
}

/** The text between the recorded surroundings, for a correction inside the quote. */
function findChangedText(anchor: Anchor, text: string): { start: number; end: number } | null {
	const { quote, prefix, suffix } = anchor;
	// An empty side means that the quote reached the edge of the block.
	const starts = prefix ? occurrences(text, prefix).map((at) => at + prefix.length) : [0];
	const ends = suffix ? occurrences(text, suffix) : [text.length];
	const recorded = utf16Index(text, anchor.start);
	const gaps = starts.flatMap((start) => {
		const end = ends.find((candidate) => candidate > start);
		return end !== undefined && end - start <= 2 * quote.length ? [{ start, end }] : [];
	});
	gaps.sort((a, b) => Math.abs(a.start - recorded) - Math.abs(b.start - recorded));
	const gap = gaps[0] ?? null;
	// Without surroundings any text would do, so it has to resemble the quote.
	if (gap && !prefix && !suffix && !resembles(quote, text)) return null;
	return gap;
}

function resembles(quote: string, text: string): boolean {
	const start = sharedStart(quote, text);
	const end = sharedEnd(quote.slice(start), text.slice(start));
	return start + end >= quote.length / 2;
}

/** Splitting and joining paragraphs moves text to another block. */
function findInOtherBlock(anchor: Anchor, texts: ReadonlyMap<string, string>): Place | null {
	const own = texts.get(anchor.block_id) ?? '';
	let found: Place | null = null;
	for (const [blockId, text] of texts) {
		if (blockId === anchor.block_id) continue;
		for (const start of occurrences(text, anchor.quote)) {
			if (!cameFrom(anchor, own, text, start)) continue;
			if (found) return null;
			found = placeOfQuote(anchor, blockId, start);
		}
	}
	return found;
}

/** Whether an occurrence in another block can have come from `own`, what is left of
 * the anchor's block. Words with hardly any text beside them are found in many places,
 * so then `own` has to end where they were cut off, and nothing new may follow them. */
function cameFrom(anchor: Anchor, own: string, text: string, start: number): boolean {
	if (!surroundingsMatch(anchor, text, start)) return false;
	if (hasEvidence(anchor, text, start)) return true;
	const { quote, prefix, suffix } = anchor;
	const left = prefix.slice(0, Math.max(0, prefix.length - start));
	const isCutOff = left ? own.endsWith(left) : own === '';
	return isCutOff && text.length - (start + quote.length) <= suffix.length;
}

/** Whether both sides agree as far as the block and the record reach. */
function surroundingsMatch({ quote, prefix, suffix }: Anchor, text: string, start: number) {
	const end = start + quote.length;
	const before = text.slice(Math.max(0, start - prefix.length), start);
	return prefix.endsWith(before) && suffix.startsWith(text.slice(end, end + suffix.length));
}
