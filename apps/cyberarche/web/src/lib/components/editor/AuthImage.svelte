<script lang="ts">
	/** Renders an image of a document, served behind bearer auth (/api/v1/...):
	 * an <img> tag can't send the Authorization header, so we fetch the bytes
	 * with the token and show them via an object URL, revoked on teardown. */
	import { loadFile } from '$lib/api/files';

	let {
		src,
		documentId,
		alt = ''
	}: { src: string; documentId: string; alt?: string } = $props();

	// The document serves an image once the block that shows it is stored, which may
	// be a moment after it was added.
	const RETRY_AFTER_MS = [1000, 3000];


	let objectUrl = $state<string | null>(null);
	let failed = $state(false);

	$effect(() => {
		const path = src;
		failed = false;
		objectUrl = null;
		let created: string | null = null;
		let cancelled = false;
		let timer: ReturnType<typeof setTimeout> | undefined;
		async function load(attempt: number) {
			try {
				const blob = await loadFile(documentId, path);
				if (cancelled) return;
				created = URL.createObjectURL(blob);
				objectUrl = created;
			} catch {
				if (cancelled) return;
				const wait = RETRY_AFTER_MS[attempt];
				if (wait) timer = setTimeout(() => load(attempt + 1), wait);
				else failed = true;
			}
		}
		void load(0);
		return () => {
			cancelled = true;
			clearTimeout(timer);
			if (created) URL.revokeObjectURL(created);
		};
	});
</script>

{#if failed}
	<div class="state" data-testid="image-error">Couldn't load image</div>
{:else if objectUrl}
	<img src={objectUrl} {alt} data-testid="auth-image" />
{:else}
	<div class="state">Loading…</div>
{/if}

<style>
	img {
		max-width: 100%;
		border-radius: var(--r-block, 8px);
		display: block;
	}
	.state {
		color: var(--tx3);
		font-size: 13px;
		padding: 12px;
	}
</style>
