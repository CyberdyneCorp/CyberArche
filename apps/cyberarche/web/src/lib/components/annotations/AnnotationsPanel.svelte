<script lang="ts">
	/** Every annotation of the document, those that lost their text included. This is
	 * also how they are reached without a pointer. */
	import type { AnnotationsVM } from '$lib/viewmodels/annotations.svelte';
	import AnnotationCard from './AnnotationCard.svelte';

	let { annotations, onclose }: { annotations: AnnotationsVM; onclose: () => void } = $props();
</script>

<aside aria-label="Highlights and notes" data-testid="annotations-panel">
	<header>
		<h2>Highlights and notes</h2>
		<button class="close" aria-label="Close highlights and notes" onclick={onclose}>✕</button>
	</header>
	{#if annotations.error}
		<p class="error" role="alert">{annotations.error}</p>
	{/if}
	{#if annotations.attaching}
		<div class="attaching" role="status" data-testid="attaching">
			<p>Select the text for this highlight in the document, then choose “Attach here”.</p>
			<button class="btn btn-secondary" onclick={() => annotations.stopAttaching()}>Cancel</button>
		</div>
	{/if}
	{#if annotations.count === 0}
		<p class="hint">
			{annotations.canAnnotate
				? 'Select text in the document to highlight it or to add a note.'
				: 'Nobody has highlighted this document yet.'}
		</p>
	{:else if !annotations.ready}
		<p class="hint">Loading…</p>
	{:else}
		<ul data-testid="annotations-attached">
			{#each annotations.attached as annotation (annotation.id)}
				<li class:active={annotations.activeId === annotation.id}>
					<AnnotationCard
						{annotation}
						{annotations}
						onreveal={() => annotations.reveal(annotation.id)}
					/>
				</li>
			{/each}
		</ul>
		{#if annotations.detached.length > 0}
			<h3>Without their text</h3>
			<p class="hint">
				The highlighted text is no longer in the document. The highlight returns if the text does.
			</p>
			<ul data-testid="annotations-detached">
				{#each annotations.detached as annotation (annotation.id)}
					<li><AnnotationCard {annotation} {annotations} /></li>
				{/each}
			</ul>
		{/if}
	{/if}
</aside>

<style>
	aside {
		width: 320px;
		min-width: 320px;
		height: 100vh;
		overflow-y: auto;
		padding: 12px 14px;
		background: var(--bg0);
		border-left: 1px solid var(--line);
	}
	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
	}
	h2,
	h3 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
	}
	h3 {
		margin-top: 18px;
	}
	.close {
		color: var(--tx3);
		padding: 3px 6px;
	}
	ul {
		list-style: none;
		margin: 10px 0 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	li,
	.attaching {
		padding: 10px 12px;
		background: var(--bg1);
		border: 1px solid var(--line);
		border-radius: var(--r-block);
	}
	li.active {
		border-color: var(--acc);
	}
	.attaching {
		margin-top: 10px;
	}
	.attaching p {
		margin: 0 0 8px;
	}
	.attaching .btn {
		padding: 4px 12px;
		font-size: 12px;
	}
	.hint {
		color: var(--tx2);
	}
	.error {
		color: var(--tx);
		border-left: 3px solid var(--rose);
		padding-left: 8px;
	}
</style>
