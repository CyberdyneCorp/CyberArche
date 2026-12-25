<script lang="ts">
	/** Opens a share link for the signed-in person and goes to its document. */
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { getDocument } from '$lib/api/documents';
	import { ApiError } from '$lib/api/http';
	import { openShareLink } from '$lib/api/sharing';
	import { signInPath } from '$lib/redirect';
	import { session } from '$lib/viewmodels/session.svelte';
	import { untrack } from 'svelte';

	let problem = $state<string | null>(null);

	const PROBLEMS: Record<number, string> = {
		403: 'This link does not work. It may have been revoked or have expired, or it belongs to another organization.',
		404: 'The document of this link is no longer there.'
	};

	async function open(linkId: string) {
		problem = null;
		try {
			const { document_id } = await openShareLink(linkId);
			const { workspace_id } = await getDocument(document_id);
			await goto(`/w/${workspace_id}/d/${document_id}`, { replaceState: true });
		} catch (error) {
			const status = error instanceof ApiError ? error.status : 0;
			problem = PROBLEMS[status] ?? 'The link could not be opened. Try again later.';
		}
	}

	$effect(() => {
		const linkId = page.params.linkId!;
		if (session.restoring) return; // wait for the cookie-based restore to settle
		if (!session.isAuthenticated) {
			void goto(signInPath(`/share/${encodeURIComponent(linkId)}`), { replaceState: true });
			return;
		}
		// A refreshed token must not open it again.
		untrack(() => void open(linkId));
	});
</script>

<main>
	{#if problem}
		<p role="alert" data-testid="share-link-problem">{problem}</p>
		<a class="btn btn-secondary" href="/">Go to my workspaces</a>
	{:else}
		<p>Opening the shared document…</p>
	{/if}
</main>

<style>
	main {
		display: grid;
		place-content: center;
		justify-items: center;
		gap: 14px;
		height: 100vh;
		padding: 0 20px;
		text-align: center;
		color: var(--tx2);
	}
	p {
		max-width: 420px;
		margin: 0;
	}
</style>
