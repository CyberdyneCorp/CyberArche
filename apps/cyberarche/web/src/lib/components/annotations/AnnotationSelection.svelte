<script lang="ts">
	/** Offers to highlight the selected text, or to attach an annotation to it. It
	 * opens below the selection: the "Ask AI" bubble is above it. */
	import { ANNOTATION_COLOURS, type Anchor, type AnnotationColour } from '$lib/api/annotations';
	import { MAX_QUOTE, codePoints, makeAnchor } from '$lib/editor/anchor';
	import { readSourceSelection } from '$lib/editor/selection';
	import type { AnnotationsVM } from '$lib/viewmodels/annotations.svelte';
	import NoteForm from './NoteForm.svelte';
	import { placeBelow } from './placement';

	let { annotations, container }: { annotations: AnnotationsVM; container: HTMLElement } =
		$props();

	interface Target {
		/** Null when this selection cannot be annotated; `problem` tells why. */
		anchor: Anchor | null;
		problem?: string;
		top: number;
		left: number;
	}
	let target = $state.raw<Target | null>(null);
	let composing = $state(false);
	let toolbar = $state<HTMLElement | null>(null);
	let pointerDown = false;
	let focusBefore: HTMLElement | null = null;

	function targetOfSelection(): Target | null {
		if (!annotations.canAnnotate) return null;
		const found = readSourceSelection(container, annotations.sourceOf);
		if (!found) return null;
		if (found === 'several-blocks') {
			const range = window.getSelection()!.getRangeAt(0);
			const position = placeBelow(range.getBoundingClientRect(), container);
			return { anchor: null, problem: 'To highlight, select text within one block.', ...position };
		}
		const position = placeBelow(found.rect, container);
		const anchor = makeAnchor(found.blockId, found.source, found.start, found.end);
		if (codePoints(anchor.quote).length > MAX_QUOTE) {
			const problem = `A highlight holds at most ${MAX_QUOTE} characters.`;
			return { anchor: null, problem, ...position };
		}
		return { anchor, ...position };
	}

	function readSelection() {
		// Moving the focus into the toolbar changes the selection, not the target.
		if (composing || toolbar?.contains(document.activeElement)) return;
		target = targetOfSelection();
	}

	function onPointerUp() {
		pointerDown = false;
		readSelection();
	}

	function compose() {
		composing = true;
		annotations.clearError();
		annotations.setDraft(target!.anchor);
	}

	function close() {
		composing = false;
		target = null;
		annotations.setDraft(null);
		if (focusBefore?.isConnected) focusBefore.focus();
		focusBefore = null;
	}

	const highlight = (colour: AnnotationColour, note: string | null = null) =>
		submit((anchor) => annotations.create(anchor, colour, note));
	const attach = () => submit(annotations.attach);

	async function submit(send: (anchor: Anchor) => Promise<boolean>) {
		const sent = target;
		const done = sent?.anchor && (await send(sent.anchor));
		if (!done || target !== sent) return; // other text was selected meanwhile
		const selection = window.getSelection();
		if (selection?.rangeCount) selection.collapseToEnd();
		close();
	}

	/** Ctrl/Cmd+Alt+H moves into the toolbar, and Escape out of it. */
	function onKeydown(event: KeyboardEvent) {
		if (!target) return;
		if (event.key === 'Escape') close();
		const shortcut = event.altKey && (event.ctrlKey || event.metaKey) && event.code === 'KeyH';
		if (!shortcut) return;
		event.preventDefault();
		focusBefore = document.activeElement as HTMLElement | null;
		toolbar?.querySelector('button')?.focus();
	}

	/** The access to annotate can end while the toolbar is open. */
	$effect(() => {
		if (!annotations.canAnnotate && target) close();
	});
</script>

<svelte:document onselectionchange={() => !pointerDown && readSelection()} />
<svelte:window
	onpointerdown={(event) => (pointerDown = !toolbar?.contains(event.target as Node))}
	onpointerup={onPointerUp}
	onpointercancel={onPointerUp}
	onkeydown={onKeydown}
/>

<!-- A button takes neither the focus nor the selection when it is pressed. -->
{#snippet action(label: string, testid: string, onclick: () => void)}
	<button
		class="action"
		data-testid={testid}
		disabled={annotations.busy}
		onmousedown={(event) => event.preventDefault()}
		{onclick}>{label}</button
	>
{/snippet}

{#if target}
	<div
		bind:this={toolbar}
		class="annotation-popover"
		class:toolbar={!composing}
		role="group"
		aria-label="Annotate the selection"
		data-testid="annotation-toolbar"
		style:top="{target.top}px"
		style:left="{target.left}px"
	>
		{#if target.problem}
			<span class="problem" role="status">{target.problem}</span>
		{:else if composing}
			<NoteForm busy={annotations.busy} onsave={highlight} oncancel={close} />
		{:else if annotations.attaching}
			{@render action('Attach here', 'attach-here', attach)}
			{@render action('Cancel', 'attach-cancel', () => annotations.stopAttaching())}
		{:else}
			{#each ANNOTATION_COLOURS as colour (colour)}
				<button
					class="annotation-swatch"
					data-colour={colour}
					data-testid="highlight-{colour}"
					title="Highlight in {colour} (Ctrl+Alt+H)"
					aria-label="Highlight in {colour}"
					disabled={annotations.busy}
					onmousedown={(event) => event.preventDefault()}
					onclick={() => highlight(colour)}
				></button>
			{/each}
			{@render action('Add note', 'highlight-note', compose)}
		{/if}
		{#if annotations.error}
			<p role="alert" data-testid="annotation-error">{annotations.error}</p>
		{/if}
	</div>
{/if}

<style>
	.toolbar {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 6px;
		width: max-content;
		max-width: 280px;
		padding: 6px 8px;
		user-select: none;
	}
	.action {
		padding: 3px 8px;
		border-radius: var(--r-control);
	}
	.action:hover {
		background: var(--accbg);
	}
	.problem {
		color: var(--tx2);
	}
</style>
