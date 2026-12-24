<script lang="ts">
	/** The colour and the note of an annotation, new or existing. */
	import { ANNOTATION_COLOURS, type AnnotationColour } from '$lib/api/annotations';

	let {
		colour = 'yellow',
		note = '',
		busy = false,
		onsave,
		oncancel
	}: {
		colour?: AnnotationColour;
		note?: string;
		busy?: boolean;
		onsave: (colour: AnnotationColour, note: string | null) => void;
		oncancel: () => void;
	} = $props();

	const group = $props.id();
	// svelte-ignore state_referenced_locally
	let chosen = $state(colour);
	// svelte-ignore state_referenced_locally
	let draft = $state(note);

	function save() {
		onsave(chosen, draft.trim() ? draft : null);
	}

	function onkeydown(event: KeyboardEvent) {
		// The editor's undo listens on the window and would change the document.
		event.stopPropagation();
		if (event.key === 'Escape') oncancel();
		if (event.key === 'Enter' && (event.ctrlKey || event.metaKey) && !busy) save();
	}

	const focus = (element: HTMLElement) => element.focus();
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<form
	data-testid="note-form"
	{onkeydown}
	onsubmit={(event) => {
		event.preventDefault();
		save();
	}}
>
	<fieldset>
		<legend>Colour</legend>
		{#each ANNOTATION_COLOURS as value (value)}
			<input
				type="radio"
				name={group}
				{value}
				class="annotation-swatch"
				data-colour={value}
				title={value}
				aria-label={value}
				bind:group={chosen}
			/>
		{/each}
	</fieldset>
	<textarea
		class="input"
		rows="3"
		aria-label="Note"
		placeholder="Note (optional)"
		bind:value={draft}
		use:focus
		data-testid="note-input"
	></textarea>
	<div class="actions">
		<button type="button" class="btn btn-secondary" onclick={oncancel}>Cancel</button>
		<button class="btn btn-primary" disabled={busy} data-testid="note-save">Save</button>
	</div>
</form>

<style>
	form {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	fieldset {
		display: flex;
		align-items: center;
		gap: 8px;
		margin: 0;
		padding: 0;
		border: none;
	}
	legend {
		float: left;
		padding: 0;
		color: var(--tx2);
		font-size: 12px;
	}
	input[type='radio'] {
		appearance: none;
		margin: 0;
	}
	input[type='radio']:checked {
		box-shadow:
			0 0 0 2px var(--bg1),
			0 0 0 4px var(--tx);
	}
	textarea {
		width: 100%;
		resize: vertical;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 6px;
	}
	.btn {
		padding: 4px 12px;
		font-size: 12px;
	}
</style>
