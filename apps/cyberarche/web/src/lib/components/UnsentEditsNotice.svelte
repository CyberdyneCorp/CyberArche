<script lang="ts">
	/** Shown when the document on screen holds edits that the server will not take,
	 * because access to edit was lost meanwhile. They are gone after a reload. */
	import { toMarkdown } from '$lib/editor/export';
	import type { BlockData } from '$lib/editor/registry';
	import { toasts } from '$lib/viewmodels/toasts.svelte';

	let { title, blocks }: { title: string; blocks: BlockData[] } = $props();

	async function copyText() {
		try {
			await navigator.clipboard.writeText(toMarkdown(title, blocks));
			toasts.success('Text copied');
		} catch {
			toasts.error("Couldn't copy the text");
		}
	}
</script>

<div class="notice" role="alert" data-testid="unsent-edits">
	<p>
		You can no longer edit this document, and some of your changes were not saved. They stay here
		until you reload the page.
	</p>
	<button class="btn btn-secondary" data-testid="copy-unsent" onclick={copyText}>Copy text</button>
</div>

<style>
	.notice {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 12px;
		margin-bottom: 18px;
		padding: 10px 14px;
		border: 1px solid var(--line2);
		border-left: 3px solid var(--rose);
		border-radius: var(--r-block);
		background: var(--bg2);
		font-size: 13px;
	}
	p {
		margin: 0;
	}
	.btn {
		flex-shrink: 0;
		padding: 4px 12px;
		font-size: 12px;
	}
</style>
