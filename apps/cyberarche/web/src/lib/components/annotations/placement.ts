export const POPOVER_WIDTH = 280;

/** Below `rect`, in the coordinates of `container`, and within its width. */
export function placeBelow(rect: DOMRect, container: HTMLElement): { top: number; left: number } {
	const box = container.getBoundingClientRect();
	const left = Math.min(rect.left - box.left, box.width - POPOVER_WIDTH);
	return { top: rect.bottom - box.top + 8, left: Math.max(0, left) };
}
