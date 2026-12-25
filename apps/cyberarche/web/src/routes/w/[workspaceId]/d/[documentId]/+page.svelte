<script lang="ts">
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import {
		getDocument,
		getDocumentPath,
		type DocumentWithRole,
		type PathCrumb
	} from '$lib/api/documents';
	import { ApiError } from '$lib/api/http';
	import AgentPanel from '$lib/components/AgentPanel.svelte';
	import Breadcrumb from '$lib/components/Breadcrumb.svelte';
	import AnnotationsPanel from '$lib/components/annotations/AnnotationsPanel.svelte';
	import BacklinksPanel from '$lib/components/BacklinksPanel.svelte';
	import BlockEditor from '$lib/components/editor/BlockEditor.svelte';
	import { registerBuiltinBlocks } from '$lib/editor/blocks';
	import ExportDialog from '$lib/components/ExportDialog.svelte';
	import HistoryModal from '$lib/components/HistoryModal.svelte';
	import ShareDialog from '$lib/components/ShareDialog.svelte';
	import UnsentEditsNotice from '$lib/components/UnsentEditsNotice.svelte';
	import { historyModal } from '$lib/viewmodels/historyModal.svelte';
	import { createAccess, type AccessVM } from '$lib/viewmodels/access.svelte';
	import { createAgentPanel, type AgentPanelVM } from '$lib/viewmodels/agent.svelte';
	import { createAnnotations, type AnnotationsVM } from '$lib/viewmodels/annotations.svelte';
	import { createConnectors, type ConnectorsVM } from '$lib/viewmodels/connectors.svelte';
	import { documentTree } from '$lib/viewmodels/document-tree.svelte';
	import { colorFor, createEditor, type EditorVM } from '$lib/viewmodels/editor.svelte';
	import { session } from '$lib/viewmodels/session.svelte';
	import { createSharing, type SharingVM } from '$lib/viewmodels/sharing.svelte';
	import { dialogs } from '$lib/viewmodels/dialogs.svelte';
	import { toasts } from '$lib/viewmodels/toasts.svelte';
	import { saveTemplate } from '$lib/api/templates';

	registerBuiltinBlocks();

	const documentId = $derived(page.params.documentId!);
	const workspaceId = $derived(page.params.workspaceId!);

	let doc = $state<DocumentWithRole | null>(null);
	let crumbs = $state<PathCrumb[]>([]);

	// The last crumb (the current document) reflects the live title, so a rename
	// updates the breadcrumb without a reload. When the path failed to load, fall
	// back to a single crumb carrying just the title.
	const displayCrumbs = $derived.by<PathCrumb[]>(() => {
		if (crumbs.length === 0) {
			return doc ? [{ kind: 'document', id: doc.id, label: doc.title }] : [];
		}
		const last = crumbs.length - 1;
		return crumbs.map((crumb, index) =>
			index === last && doc ? { ...crumb, label: doc.title } : crumb
		);
	});

	async function saveAsTemplate() {
		const name = await dialogs.prompt({
			title: 'Save as template',
			message: 'Name this template — new documents can be created from it.',
			placeholder: 'e.g. Meeting notes',
			initial: doc?.title && doc.title !== 'Untitled' ? doc.title : '',
			confirmLabel: 'Save'
		});
		if (name === null) return;
		try {
			await saveTemplate(workspaceId, name.trim() || 'Untitled template', documentId);
			toasts.success('Saved as template');
		} catch {
			toasts.error("Couldn't save the template");
		}
	}
	let titleDraft = $state('');
	const savedTitle = $derived(!doc || doc.title === 'Untitled' ? '' : doc.title);
	let editor = $state<EditorVM | null>(null);
	let agent = $state<AgentPanelVM | null>(null);
	let agentOpen = $state(false);
	let annotations = $state<AnnotationsVM | null>(null);
	let annotationsOpen = $state(false);
	let sharing = $state<SharingVM | null>(null);
	let shareAccess = $state<AccessVM | null>(null);
	let problem = $state<string | null>(null);
	let exportOpen = $state(false);

	let connectors = $state<ConnectorsVM | null>(null);

	$effect(() => {
		agent = createAgentPanel(documentId, {
			// Insert applies to the live editor doc (CRDT peer): immediate and
			// offline-safe, rather than a server round-trip the offline tab can't see.
			insertLocal: (blocks) => editor?.insertBlocks(blocks as never)
		});
		const connectorsVm = createConnectors(workspaceId);
		connectors = connectorsVm;
		// Someone without a role in the workspace has no connectors.
		void Promise.resolve(connectorsVm.load()).catch(() => {});
	});

	// On its own: the loads above run again when the access token is refreshed,
	// which must not replace a view model with a change in progress.
	$effect(() => {
		const sharingVm = createSharing(documentId);
		sharing = sharingVm;
		void sharingVm.load();
	});

	function problemOf(error: unknown): string {
		const refused = error instanceof ApiError && [403, 404].includes(error.status);
		return refused
			? 'This document does not exist, or you do not have access to it.'
			: 'The document could not be loaded. Reload the page to try again.';
	}

	// Edits that were not saved stay on screen, so that they can be copied.
	const closed = $derived(editor?.accessEnded === true && !editor.unsentEdits);

	// Depends only on documentId — never on `editor`, which it writes
	// (reading it here would loop the effect through create/destroy).
	$effect(() => {
		const id = documentId;
		let instance: EditorVM | null = null;
		let cancelled = false;
		doc = null;
		crumbs = [];
		problem = null;
		shareAccess = null;

		// Load the breadcrumb path in parallel; a failure leaves crumbs empty and
		// the header falls back to just the title.
		getDocumentPath(id)
			.then((path) => {
				if (!cancelled) crumbs = path;
			})
			.catch(() => {});

		getDocument(id).then((loaded) => {
			if (cancelled) return;
			doc = loaded;
			titleDraft = savedTitle;
			if (session.getAccessToken()) {
				// Pass the session itself, not a token snapshot: the WS reconnects
				// long after a 15-minute access token has expired.
				instance = createEditor(id, session, session.userId ?? 'me', loaded.role ?? null);
				editor = instance;
				annotations = createAnnotations(instance);
			}
		}).catch((error) => {
			if (!cancelled) problem = problemOf(error);
		});

		return () => {
			cancelled = true;
			instance?.destroy();
			editor = null;
			annotations = null;
		};
	});

	// Again on each connection, and when the server tells of a change.
	$effect(() => {
		void editor?.annotationsRevision;
		void annotations?.load();
	});

	function openShare() {
		if (doc) shareAccess = createAccess({ kind: 'document', id: doc.id, name: doc.title });
	}

	const readOnly = $derived(editor?.readOnly ?? true);

	async function commitTitle() {
		if (!doc) return;
		const { id, title } = doc;
		const next = titleDraft.trim() || 'Untitled';
		if (next === title) return;
		try {
			if (readOnly) throw new Error('You can no longer edit this document');
			await documentTree.rename(id, next);
			if (doc?.id === id) doc = { ...doc, title: next };
		} catch (error) {
			toasts.error((error as Error).message || "Couldn't rename the document");
			// After any other failure it stays, and leaving the field tries again.
			const refused = readOnly || (error instanceof ApiError && error.status === 403);
			if (refused && doc?.id === id) titleDraft = savedTitle;
		}
	}

	const STATUS_LABELS = { connected: 'Synced', connecting: 'Connecting…' };
	const statusLabel = $derived.by(() => {
		const status = editor?.status ?? 'offline';
		if (status !== 'offline') return STATUS_LABELS[status];
		return readOnly ? 'Offline' : 'Offline — will sync';
	});
</script>

{#if closed || problem}
	<div class="loading" role="alert" data-testid="document-closed">
		{problem ?? 'You no longer have access to this document.'}
	</div>
{:else if doc}
	<div class="split">
	<article class="doc">
		<header class="topbar">
			<Breadcrumb crumbs={displayCrumbs} {workspaceId} onNavigate={(path) => goto(path)} />
			<div class="right">
				{#if editor && editor.peers.length > 0}
					<div class="presence" data-testid="presence">
						{#each editor.peers.slice(0, 4) as peer (peer.user_id)}
							<span class="avatar" style:background={colorFor(peer.user_id)}>
								{peer.user_id.slice(0, 2).toUpperCase()}
							</span>
						{/each}
					</div>
				{/if}
				{#if editor && readOnly}
					<span class="chip" data-testid="read-only">Read only</span>
				{/if}
				<span
					class="chip"
					class:chip-accent={editor?.status === 'connected'}
					data-testid="sync-status">{statusLabel}</span
				>
				{#if annotations}
					<button
						class="btn btn-secondary export"
						data-testid="annotations-toggle"
						title="Highlights and notes"
						aria-expanded={annotationsOpen}
						onclick={() => (annotationsOpen = !annotationsOpen)}
						>Notes{annotations.count ? ` (${annotations.count})` : ''}</button
					>
				{/if}
				<button
					class="btn btn-secondary export"
					data-testid="save-template"
					title="Save this document as a reusable template"
					onclick={saveAsTemplate}>Save as template</button
				>
				<button
					class="btn btn-secondary export"
					data-testid="open-history"
					title="Version history"
					onclick={() => historyModal.open()}>History</button
				>
				<button
					class="btn btn-secondary export"
					data-testid="export-open"
					title="Export document"
					onclick={() => (exportOpen = true)}>Export</button
				>
				<button
					class="btn btn-primary share"
					data-testid="share-open"
					onclick={openShare}>Share</button
				>
				<button
					class="agent-toggle"
					class:open={agentOpen}
					title="Agent"
					data-testid="agent-toggle"
					onclick={() => (agentOpen = !agentOpen)}>✦</button
				>
			</div>
		</header>

		<div class="canvas">
			{#if editor?.unsentEdits}
				<UnsentEditsNotice title={doc.title} blocks={editor.blocks} />
			{/if}
			<input
				class="title"
				placeholder="Untitled"
				readonly={readOnly}
				bind:value={() => (readOnly ? savedTitle : titleDraft), (next) => (titleDraft = next)}
				onblur={commitTitle}
				onkeydown={(event) => event.key === 'Enter' && (event.target as HTMLInputElement).blur()}
				data-testid="doc-title"
			/>
			{#if editor}
				<BlockEditor {editor} {sharing} {annotations} />
			{/if}
			<BacklinksPanel documentId={doc.id} />
		</div>
	</article>
	{#if annotations && (annotationsOpen || annotations.attaching)}
		<AnnotationsPanel
			{annotations}
			onclose={() => {
				annotationsOpen = false;
				annotations?.stopAttaching();
			}}
		/>
	{/if}
	{#if agentOpen && agent}
		<AgentPanel
			{agent}
			{connectors}
			{workspaceId}
			focusedBlockId={editor?.focusedId ?? null}
			{readOnly}
			onclose={() => (agentOpen = false)}
		/>
	{/if}
	{#if shareAccess}
		<ShareDialog access={shareAccess} onclose={() => (shareAccess = null)} />
	{/if}
	{#if exportOpen}
		<ExportDialog
			documentId={doc.id}
			title={doc.title}
			blocks={editor?.blocks ?? []}
			onclose={() => (exportOpen = false)}
		/>
	{/if}
	{#if historyModal.isOpen}
		<HistoryModal documentId={doc.id} {readOnly} />
	{/if}
	</div>
{:else}
	<div class="loading">Loading…</div>
{/if}

<style>
	.split {
		display: flex;
		height: 100%;
	}
	.doc {
		flex: 1;
		display: flex;
		flex-direction: column;
		min-height: 100%;
		min-width: 0;
		overflow-y: auto;
	}
	.share {
		padding: 4px 12px;
		font-size: 12px;
	}
	.export {
		padding: 4px 12px;
		font-size: 12px;
	}
	.agent-toggle {
		padding: 3px 9px;
		border-radius: var(--r-control);
		color: var(--ai);
		font-size: 14px;
	}
	.agent-toggle:hover,
	.agent-toggle.open {
		background: var(--aibg);
	}
	.topbar {
		position: sticky;
		top: 0;
		z-index: 10;
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 10px 20px;
		background: var(--bg1);
		border-bottom: 1px solid var(--line);
	}
	.right {
		display: flex;
		align-items: center;
		gap: 10px;
	}
	.presence {
		display: flex;
	}
	.avatar {
		display: grid;
		place-items: center;
		width: 22px;
		height: 22px;
		border-radius: 50%;
		color: #fff;
		font-size: 9px;
		font-weight: 600;
		border: 2px solid var(--bg1);
		margin-left: -6px;
	}
	.canvas {
		width: min(760px, 92%);
		margin: 0 auto;
		padding: 48px 0 120px;
	}
	.title {
		width: 100%;
		border: none;
		outline: none;
		background: transparent;
		font-family: var(--font-ui);
		font-size: 34px;
		font-weight: 700;
		color: var(--tx);
		padding: 0;
		margin-bottom: 18px;
	}
	.title::placeholder {
		color: var(--tx3);
	}
	.loading {
		display: grid;
		place-items: center;
		height: 100%;
		color: var(--tx3);
	}
</style>
