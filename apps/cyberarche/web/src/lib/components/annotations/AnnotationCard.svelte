<script lang="ts">
	/** One annotation: its text, its note, and what the reader may do with it. */
	import type { AnnotationColour } from '$lib/api/annotations';
	import type { AnnotationsVM, PlacedAnnotation } from '$lib/viewmodels/annotations.svelte';
	import { dialogs } from '$lib/viewmodels/dialogs.svelte';
	import NoteForm from './NoteForm.svelte';

	let {
		annotation,
		annotations,
		onreveal,
		onwriting
	}: {
		annotation: PlacedAnnotation;
		annotations: AnnotationsVM;
		/** Bring the text into view; left out where it is in view already. */
		onreveal?: () => void;
		/** Told when the form for the note opens and closes. */
		onwriting?: (writing: boolean) => void;
	} = $props();

	let editing = $state(false);

	const own = $derived(annotation.author_id === annotations.userId);
	const canChange = $derived(annotations.canChange(annotation));
	const status = $derived.by(() => {
		if (!annotation.place) return 'Text not found';
		return annotation.place.changed ? 'Text changed' : null;
	});

	function write(writing: boolean) {
		editing = writing;
		onwriting?.(writing);
	}

	async function save(colour: AnnotationColour, note: string | null) {
		if (await annotations.update(annotation.id, { colour, note })) write(false);
	}

	async function remove() {
		const { id } = annotation; // the card can close while the dialog is open
		const confirmed = await dialogs.confirm({
			title: 'Delete highlight',
			message: annotation.note
				? 'Delete this highlight and its note? This cannot be undone.'
				: 'Delete this highlight? This cannot be undone.',
			confirmLabel: 'Delete',
			danger: true
		});
		if (confirmed) await annotations.remove(id);
	}
</script>

<article class="card" data-testid="annotation" data-annotation-id={annotation.id}>
	<header>
		<span
			class="annotation-swatch"
			data-colour={annotation.colour}
			role="img"
			aria-label={annotation.colour}
		></span>
		<span class="author">{own ? 'You' : annotation.author_id.slice(0, 8)}</span>
		{#if status}
			<span class="chip" data-testid="annotation-status">{status}</span>
		{/if}
	</header>
	{#if onreveal && annotation.place}
		<button class="quote" title="Show in the document" onclick={onreveal}
			>{annotation.anchor.quote}</button
		>
	{:else}
		<p class="quote">{annotation.anchor.quote}</p>
	{/if}
	{#if editing && canChange}
		<NoteForm
			colour={annotation.colour}
			note={annotation.note ?? ''}
			busy={annotations.busy}
			onsave={save}
			oncancel={() => write(false)}
		/>
	{:else}
		{#if annotation.note}
			<p class="note" data-testid="annotation-note">{annotation.note}</p>
		{/if}
		<div class="actions">
			{#if canChange}
				<button data-testid="annotation-edit" onclick={() => write(true)}
					>{annotation.note ? 'Edit' : 'Add note'}</button
				>
				{#if status}
					<button
						data-testid="annotation-attach"
						onclick={() => annotations.startAttaching(annotation.id)}>Attach to other text</button
					>
				{/if}
			{/if}
			{#if annotations.canDelete(annotation)}
				<button class="danger" data-testid="annotation-delete" onclick={remove}>Delete</button>
			{/if}
		</div>
	{/if}
</article>

<style>
	.card {
		display: flex;
		flex-direction: column;
		gap: 6px;
	}
	header {
		display: flex;
		align-items: center;
		gap: 6px;
	}
	header .annotation-swatch {
		width: 14px;
		height: 14px;
	}
	.author {
		font-size: 12px;
		color: var(--tx2);
	}
	.quote {
		margin: 0;
		padding: 0 0 0 8px;
		border-left: 2px solid var(--line2);
		color: var(--tx2);
		text-align: left;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 4;
		line-clamp: 4;
		overflow: hidden;
	}
	button.quote:hover {
		color: var(--tx);
	}
	.note {
		margin: 0;
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	.actions {
		display: flex;
		gap: 10px;
		font-size: 12px;
		color: var(--acc-strong);
	}
	.actions button {
		padding: 2px 0;
	}
	.actions button:hover {
		text-decoration: underline;
	}
	.danger {
		color: var(--tx2);
	}
</style>
