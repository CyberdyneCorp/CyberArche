<script lang="ts">
	/** Shows annotations over the text of the editor. It reads the editor's elements
	 * and never changes them. */
	import { untrack } from 'svelte';

	import type { Place } from '$lib/editor/anchor';
	import { paintHighlights, type Painted } from '$lib/editor/highlights';
	import { mapSource, rangeOf, type SourceMap } from '$lib/editor/source-map';
	import type { AnnotationsVM, PlacedAnnotation } from '$lib/viewmodels/annotations.svelte';
	import AnnotationCard from './AnnotationCard.svelte';
	import AnnotationSelection from './AnnotationSelection.svelte';
	import { placeBelow } from './placement';

	/** `container` holds the editor's blocks, and is positioned. */
	let { annotations, container }: { annotations: AnnotationsVM; container: HTMLElement } =
		$props();

	interface Shown {
		annotation: PlacedAnnotation;
		range: Range;
	}
	let shown = $state.raw<Shown[]>([]);

	/** Finds DOM ranges, mapping each block at most once. */
	function rangeFinder(): (place: Place) => Range | null {
		const maps = new Map<string, SourceMap | null>();
		return (place) => {
			if (!maps.has(place.blockId)) maps.set(place.blockId, mapBlock(place.blockId));
			const map = maps.get(place.blockId);
			return map ? rangeOf(map, place) : null;
		};
	}

	function mapBlock(blockId: string): SourceMap | null {
		const editable = container.querySelector<HTMLElement>(
			`[data-block-id="${CSS.escape(blockId)}"] .editable`
		);
		const source = annotations.sourceOf(blockId);
		return editable && source !== null ? mapSource(editable, source) : null;
	}

	function paint() {
		const find = rangeFinder();
		const found = annotations.attached.flatMap((annotation): Shown[] => {
			const range = find(annotation.place!);
			return range ? [{ annotation, range }] : [];
		});
		const draft = annotations.draftPlace && find(annotations.draftPlace);
		paintHighlights([
			...found.flatMap(stylesOf),
			...(draft ? [{ range: draft, style: 'draft' as const }] : [])
		]);
		shown = found;
	}

	function stylesOf({ annotation: { colour, id, place }, range }: Shown): Painted[] {
		const style = place!.changed ? (`${colour}-changed` as const) : colour;
		const painted: Painted[] = [{ range, style }];
		if (id === annotations.activeId) painted.push({ range, style: 'active' });
		return painted;
	}

	$effect(paint);
	$effect(() => () => paintHighlights([]));

	// The text on screen also changes by itself: a block shows its source while it
	// is edited, and all blocks open again when the caller's level changes.
	$effect(() => {
		const observer = new MutationObserver((records) => {
			if (records.some(touchesText)) paint();
		});
		observer.observe(container, { childList: true, characterData: true, subtree: true });
		return () => observer.disconnect();
	});

	function touchesText({ target, addedNodes }: MutationRecord): boolean {
		const element = target instanceof Element ? target : target.parentElement;
		if (element?.closest('.editable')) return true;
		return [...addedNodes].some(
			(node) =>
				node instanceof Element &&
				(node.matches('.editable') || node.querySelector('.editable') !== null)
		);
	}

	$effect(() => {
		const id = annotations.revealed?.id;
		const found = untrack(() => shown.find(({ annotation }) => annotation.id === id));
		found?.range.startContainer.parentElement?.scrollIntoView({ block: 'center' });
	});

	// ---- the note of a highlight that was clicked ----------------------------

	let openId = $state<string | null>(null);
	let popover = $state<HTMLElement | null>(null);
	const open = $derived(
		[...annotations.attached, ...annotations.detached].find(({ id }) => id === openId) ?? null
	);
	let position = $state.raw<{ top: number; left: number } | null>(null);

	/** A note that is being written stays open, also when its text is gone. */
	$effect(() => {
		const found = shown.find(({ annotation }) => annotation.id === openId);
		if (found) position = placeBelow(found.range.getBoundingClientRect(), container);
		else if (!untrack(keepsOpen)) position = null;
	});

	const keepsOpen = () => Boolean(popover?.querySelector('form'));

	function openNote(id: string | null) {
		openId = id;
		annotations.activate(id);
	}
	function closeNote() {
		if (openId !== null && !keepsOpen()) openNote(null);
	}

	/** The shortest highlight at a point, which is the innermost one. */
	function annotationAt(x: number, y: number): string | null {
		const hit = shown.filter(({ range }) =>
			[...range.getClientRects()].some(
				(box) => x >= box.left && x <= box.right && y >= box.top && y <= box.bottom
			)
		);
		const length = ({ annotation: { place } }: Shown) => place!.end - place!.start;
		hit.sort((a, b) => length(a) - length(b));
		return hit[0]?.annotation.id ?? null;
	}

	/** Found when the pointer goes down: a block that then takes the focus shows its
	 * source, which moves the text. */
	let pressed: string | null = null;

	function onPointerDown(event: PointerEvent) {
		if (popover?.contains(event.target as Node)) return;
		closeNote();
		pressed = annotationAt(event.clientX, event.clientY);
	}

	function onClick(event: MouseEvent) {
		const onText = (event.target as Element).closest('.editable') !== null;
		const onLink = (event.target as Element).closest('a, .wikilink') !== null;
		const selecting = window.getSelection()?.isCollapsed === false;
		if (pressed && onText && !onLink && !selecting && !keepsOpen()) openNote(pressed);
	}

	$effect(() => {
		container.addEventListener('click', onClick);
		container.addEventListener('input', closeNote);
		return () => {
			container.removeEventListener('click', onClick);
			container.removeEventListener('input', closeNote);
		};
	});
</script>

<svelte:window
	onpointerdown={onPointerDown}
	onkeydown={(event) => event.key === 'Escape' && closeNote()}
/>

<AnnotationSelection {annotations} {container} />

{#if open && position}
	{#key open.id}
		<div
			bind:this={popover}
			class="annotation-popover"
			role="group"
			aria-label="Highlight"
			data-testid="annotation-popover"
			style:top="{position.top}px"
			style:left="{position.left}px"
		>
			{#if annotations.error}
				<p role="alert">{annotations.error}</p>
			{/if}
			<AnnotationCard annotation={open} {annotations} />
		</div>
	{/key}
{/if}
