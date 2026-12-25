import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

import { ANNOTATION_COLOURS } from '$lib/api/annotations';

/** The colours of annotations in both themes, by the contrast formula of WCAG. */

const css = readFileSync('src/app.css', 'utf8');
const THEMES = { light: ':root {', dark: ":root[data-theme='dark'] {" };

function tokensOf(selector: string): Map<string, string> {
	const start = css.indexOf(selector);
	const block = css.slice(start, css.indexOf('\n}', start));
	return new Map([...block.matchAll(/(--[\w-]+): ([^;]+);/g)].map((match) => [match[1], match[2]]));
}

function luminance(colour: string): number {
	const hex = /^#([0-9a-f]{6})$/.exec(colour)?.[1];
	const [r, g, b] = hex
		? [0, 2, 4].map((at) => linear(parseInt(hex.slice(at, at + 2), 16) / 255))
		: fromOklch(colour);
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

const linear = (value: number) =>
	value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;

function fromOklch(colour: string): number[] {
	const [l, c, h] = /^oklch\(([\d.]+) ([\d.]+) ([\d.]+)\)$/.exec(colour)!.slice(1).map(Number);
	const a = c * Math.cos((h * Math.PI) / 180);
	const b = c * Math.sin((h * Math.PI) / 180);
	const long = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
	const medium = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
	const short = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
	return [
		4.0767416621 * long - 3.3077115913 * medium + 0.2309699292 * short,
		-1.2684380046 * long + 2.6097574011 * medium - 0.3413193965 * short,
		-0.0041960863 * long - 0.7034186147 * medium + 1.707614701 * short
	].map((value) => Math.min(1, Math.max(0, value)));
}

function contrast(a: string, b: string): number {
	const [dark, light] = [luminance(a), luminance(b)].sort((x, y) => x - y);
	return (light + 0.05) / (dark + 0.05);
}

describe.each(Object.entries(THEMES))('annotation colours, %s', (_, selector) => {
	const tokens = tokensOf(selector);
	const token = (name: string) => tokens.get(name)!;

	it.each(ANNOTATION_COLOURS)('%s keeps text readable and stands out from the page', (colour) => {
		const tint = token(`--note-${colour}`);
		const line = token(`--note-${colour}-line`);
		for (const text of ['--tx', '--tx2', '--tx3', '--acc-strong']) {
			expect(contrast(token(text), tint), text).toBeGreaterThanOrEqual(4.5);
		}
		expect(contrast(line, token('--bg1'))).toBeGreaterThanOrEqual(3);
		expect(contrast(line, tint)).toBeGreaterThanOrEqual(3);
	});

	it('keeps the emphasized text readable', () => {
		expect(contrast(token('--tx'), token('--accbg2'))).toBeGreaterThanOrEqual(4.5);
	});
});
