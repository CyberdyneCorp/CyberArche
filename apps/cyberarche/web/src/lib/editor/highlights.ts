/** Paints annotations with the CSS Custom Highlight API: the browser colours DOM
 * ranges, and the document's elements stay as they are. The styles are in
 * `app.css`. A browser without it still lists the annotations in the panel. */

import type { AnnotationColour } from '$lib/api/annotations';

export interface Painted {
	range: Range;
	style: AnnotationColour | `${AnnotationColour}-changed` | 'active' | 'draft';
}

const PREFIX = 'annotation-';
/** Above the colours, whatever the order in which they are painted. */
const ON_TOP = new Set(['active', 'draft']);

export function paintHighlights(painted: Painted[]): void {
	const registry = globalThis.CSS?.highlights;
	if (!registry) return;
	for (const name of [...registry.keys()]) {
		if (name.startsWith(PREFIX)) registry.delete(name);
	}
	for (const { range, style } of painted) {
		const highlight = registry.get(PREFIX + style) ?? new Highlight();
		highlight.priority = ON_TOP.has(style) ? 1 : 0;
		highlight.add(range);
		registry.set(PREFIX + style, highlight);
	}
}
