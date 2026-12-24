<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import type { Document } from '$lib/api/documents';
	import type { Folder } from '$lib/api/folders';
	import { documentTree } from '$lib/viewmodels/document-tree.svelte';
	import {
		createCollectionList,
		type CollectionListVM
	} from '$lib/viewmodels/collection.svelte';
	import { dialogs } from '$lib/viewmodels/dialogs.svelte';
	import { docTitles } from '$lib/viewmodels/doc-titles';
	import { graphView } from '$lib/viewmodels/graph-view.svelte';
	import { session } from '$lib/viewmodels/session.svelte';
	import { canEdit } from '$lib/access';
	import type { ShareRole } from '$lib/api/sharing';
	import { createAccess, type AccessVM } from '$lib/viewmodels/access.svelte';
	import {
		isOwn,
		type FolderNode,
		type TeamspaceNode,
		type TeamspacesVM
	} from '$lib/viewmodels/teamspaces.svelte';
	import { commandPalette } from '$lib/viewmodels/commandPalette.svelte';
	import { settingsModal } from '$lib/viewmodels/settingsModal.svelte';
	import { workspaceChatOpen } from '$lib/viewmodels/workspaceChat.svelte';
	import { meetingNotesModal } from '$lib/viewmodels/meetingNotesModal.svelte';
	import { importDocuments, IMPORT_ACCEPT } from '$lib/viewmodels/import-documents';
	import { moveItem, type Destination, type MovedItem } from '$lib/viewmodels/moves';
	import { toasts } from '$lib/viewmodels/toasts.svelte';
	import ContextMenu from './ContextMenu.svelte';
	import ShareDialog from './ShareDialog.svelte';
	import NotificationsBell from './NotificationsBell.svelte';
	import TeamspaceMembersDialog from './TeamspaceMembersDialog.svelte';
	import TemplatePicker from './TemplatePicker.svelte';
	import TreeItem from './TreeItem.svelte';
	import WorkspaceSwitcher from './WorkspaceSwitcher.svelte';

	let {
		workspaceId,
		teamspaces
	}: { workspaceId: string; teamspaces: TeamspacesVM | null } = $props();

	const isMember = $derived(documentTree.isMember !== false);

	let creatingTeamspace = $state(false);
	let teamspaceName = $state('');

	let collectionsVM = $state<CollectionListVM | null>(null);
	$effect(() => {
		if (!documentTree.isMember) return;
		const vm = createCollectionList(workspaceId);
		collectionsVM = vm;
		vm.load();
	});

	async function newCollection() {
		const name = (
			await dialogs.prompt({
				title: 'New collection',
				placeholder: 'Collection name',
				confirmLabel: 'Create'
			})
		)?.trim();
		if (!name || !collectionsVM) return;
		const collection = await collectionsVM.create(name);
		if (collection) await goto(`/w/${workspaceId}/c/${collection.id}`);
		else toasts.error(collectionsVM.error ?? "Couldn't create collection");
	}

	const collectionHref = (id: string) => `/w/${workspaceId}/c/${id}`;

	async function newDocument(teamspaceId?: string) {
		const document = await documentTree.create('', undefined, teamspaceId);
		if (teamspaceId) await teamspaces?.reload(teamspaceId);
		await goto(`/w/${workspaceId}/d/${document.id}`);
	}

	let importInput = $state<HTMLInputElement | null>(null);

	async function onImportPick(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = ''; // allow re-picking the same file
		if (!file) return;
		try {
			const first = await importDocuments(workspaceId, file);
			if (first) await goto(`/w/${workspaceId}/d/${first.id}`);
			else toasts.error('That file had no importable content.');
		} catch {
			toasts.error("Couldn't import that file.");
		}
	}

	async function newFolder(teamspaceId: string | null, parent?: Folder) {
		if (!teamspaces) return;
		const name = (
			await dialogs.prompt({
				title: parent ? `New folder in “${parent.name}”` : 'New folder',
				placeholder: 'Folder name',
				confirmLabel: 'Create'
			})
		)?.trim();
		if (!name) return;
		const folder = parent
			? await teamspaces.createSubfolder(name, parent)
			: await teamspaces.createFolder(name, teamspaceId);
		if (folder) toasts.success(`Created folder “${name}”`);
		else toasts.error(teamspaces.error ?? "Couldn't create folder");
	}

	/** Creates a document where the caller may not be allowed to, and opens it. */
	async function createAndOpen(create: () => Promise<Document>) {
		try {
			const document = await create();
			await goto(docHref(document));
		} catch (error) {
			toasts.error(`Couldn't create the document: ${(error as Error).message}`);
		}
	}

	async function newDocumentInFolder(folder: Folder) {
		if (!teamspaces) return;
		const { createDocumentIn } = teamspaces;
		await createAndOpen(() => createDocumentIn(folder));
	}

	async function createTeamspace(event: SubmitEvent) {
		event.preventDefault();
		const name = teamspaceName.trim();
		if (!name || !teamspaces) return;
		await teamspaces.create(name);
		teamspaceName = '';
		creatingTeamspace = false;
	}

	async function confirmPurge(id: string, title: string) {
		// Permanent and unrecoverable — confirm before purging.
		const ok = await dialogs.confirm({
			title: 'Delete permanently',
			message: `Permanently delete “${title || 'Untitled'}”? This cannot be undone.`,
			confirmLabel: 'Delete forever',
			danger: true
		});
		if (!ok) return;
		await documentTree.purge(id);
		toasts.success('Deleted permanently');
	}

	async function restoreAllTrash() {
		const ids = documentTree.trash.map((d) => d.id);
		if (ids.length === 0) return;
		for (const id of ids) await documentTree.restore(id);
		await refresh();
		toasts.success(ids.length === 1 ? 'Restored 1 document' : `Restored ${ids.length} documents`);
	}

	async function emptyTrash() {
		const ids = documentTree.trash.map((d) => d.id);
		if (ids.length === 0) return;
		const ok = await dialogs.confirm({
			title: 'Empty trash',
			message: `Permanently delete ${
				ids.length === 1 ? 'this document' : `all ${ids.length} documents`
			} in the trash? This cannot be undone.`,
			confirmLabel: 'Delete all',
			danger: true
		});
		if (!ok) return;
		for (const id of ids) await documentTree.purge(id);
		toasts.success('Trash emptied');
	}

	async function signOut() {
		session.logout();
		await goto('/signin');
	}

	// A favourite or shared document can be in another workspace.
	const docHref = (doc: Document) => `/w/${doc.workspace_id}/d/${doc.id}`;

	// --- drag documents into a teamspace / folder / private -------------------
	let dropTarget = $state<string | null>(null); // id of the hovered target

	async function refresh() {
		await Promise.all([teamspaces?.load(), documentTree.open(workspaceId)]);
	}

	// --- context menu + delete flows ------------------------------------------
	interface MenuItem {
		label: string;
		danger?: boolean;
		testid?: string;
		onSelect: () => void;
	}
	let menu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);

	function onKebab(event: MouseEvent, items: MenuItem[]) {
		const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
		menu = { x: rect.left, y: rect.bottom + 4, items };
	}

	function onContext(event: MouseEvent, items: MenuItem[]) {
		event.preventDefault();
		menu = { x: event.clientX, y: event.clientY, items };
	}

	const teamspaceMenu = (node: TeamspaceNode): MenuItem[] => [
		{
			label: 'Open graph',
			testid: 'teamspace-graph',
			onSelect: () =>
				graphView.open({
					kind: 'teamspace',
					id: node.teamspace.id,
					name: node.teamspace.name
				})
		},
		{
			label: 'Manage members',
			testid: 'teamspace-members',
			onSelect: () => (membersFor = node)
		},
		{
			label: 'Export (ZIP)',
			testid: 'teamspace-export',
			onSelect: () => exportTeamspaceFlow(node)
		},
		{
			label: 'Delete teamspace',
			danger: true,
			testid: 'teamspace-delete',
			onSelect: () => deleteTeamspaceFlow(node)
		}
	];

	/** The role on a folder under "Shared with me", and on the shared folder that
	 * contains it, if any; null for folders of the workspace. */
	type Shared = { role: ShareRole; container: ShareRole | null } | null;
	/** A folder inside can have a share of its own, which gives a stronger role. */
	const inShared = (folder: Folder, shared: Shared): Shared =>
		shared && { role: folder.role ?? shared.role, container: shared.role };
	const mayEdit = (shared: Shared) => !shared || canEdit(shared.role);

	/** Without what a share does not allow. Deleting a folder needs Owner on it, or
	 * Write on the folder that contains it. */
	function folderMenu(fn: FolderNode, shared: Shared): MenuItem[] {
		const isOwner = !shared || shared.role === 'owner';
		const allowed: Record<string, boolean> = {
			'folder-add-folder': mayEdit(shared),
			'folder-share': isOwner,
			'folder-delete': isOwner || canEdit(shared.container)
		};
		return allFolderActions(fn).filter((item) => allowed[item.testid ?? ''] ?? true);
	}

	const allFolderActions = (fn: FolderNode): MenuItem[] => [
		{
			label: 'Share',
			testid: 'folder-share',
			onSelect: () =>
				(shareAccess = createAccess({ kind: 'folder', id: fn.folder.id, name: fn.folder.name }))
		},
		{
			label: 'New folder',
			testid: 'folder-add-folder',
			onSelect: () => newFolder(null, fn.folder)
		},
		{
			label: 'Open graph',
			testid: 'folder-graph',
			onSelect: () =>
				graphView.open({ kind: 'folder', id: fn.folder.id, name: fn.folder.name })
		},
		{
			label: 'Export (ZIP)',
			testid: 'folder-export',
			onSelect: () => exportFolderFlow(fn)
		},
		{
			label: 'Delete folder',
			danger: true,
			testid: 'folder-delete',
			onSelect: () => deleteFolderFlow(fn)
		}
	];

	let membersFor = $state<TeamspaceNode | null>(null);
	let shareAccess = $state<AccessVM | null>(null);
	let templatePickerOpen = $state(false);

	async function exportTeamspaceFlow(node: TeamspaceNode) {
		const { teamspaceDocuments } = await import('$lib/api/teamspaces');
		const { exportScopeZip } = await import('$lib/editor/zip-export');
		try {
			const docs = await teamspaceDocuments(node.teamspace.id);
			if (!docs.length) return toasts.error('No documents to export');
			toasts.success(`Exporting ${docs.length} document${docs.length > 1 ? 's' : ''}…`);
			const n = await exportScopeZip(node.teamspace.name, docs);
			toasts.success(`Exported ${n} document${n === 1 ? '' : 's'}`);
		} catch {
			toasts.error(`Couldn't export “${node.teamspace.name}”`);
		}
	}

	async function exportFolderFlow(fn: FolderNode) {
		const { folderDocuments } = await import('$lib/api/folders');
		const { exportScopeZip } = await import('$lib/editor/zip-export');
		try {
			const docs = await folderDocuments(fn.folder.id);
			if (!docs.length) return toasts.error('No documents to export');
			toasts.success(`Exporting ${docs.length} document${docs.length > 1 ? 's' : ''}…`);
			const n = await exportScopeZip(fn.folder.name, docs);
			toasts.success(`Exported ${n} document${n === 1 ? '' : 's'}`);
		} catch {
			toasts.error(`Couldn't export “${fn.folder.name}”`);
		}
	}

	function docsPhrase(count: number): string {
		if (count <= 0) return 'no documents';
		return count === 1 ? 'its 1 document' : `its ${count} documents`;
	}

	async function deleteTeamspaceFlow(node: TeamspaceNode) {
		const ts = node.teamspace;
		let count = node.documents.length;
		const { teamspaceDocuments, deleteTeamspace } = await import('$lib/api/teamspaces');
		try {
			count = (await teamspaceDocuments(ts.id)).length;
		} catch {
			/* fall back to the loaded count */
		}
		const ok = await dialogs.confirm({
			title: 'Delete teamspace',
			message: `Delete “${ts.name}” and move ${docsPhrase(count)} to Trash? Its folders will be removed.`,
			confirmLabel: 'Delete',
			danger: true
		});
		if (!ok) return;
		try {
			await deleteTeamspace(ts.id);
			toasts.success(`Deleted “${ts.name}”`);
			await refresh();
		} catch {
			toasts.error(`Couldn't delete “${ts.name}”`);
		}
	}

	async function deleteFolderFlow(fn: FolderNode) {
		const folder = fn.folder;
		const { folderDocuments, deleteFolder } = await import('$lib/api/folders');
		let count = fn.documents.length;
		try {
			count = (await folderDocuments(folder.id)).length;
		} catch {
			/* fall back to the loaded count */
		}
		const ok = await dialogs.confirm({
			title: 'Delete folder',
			message: `Delete folder “${folder.name}” and move ${docsPhrase(count)} to Trash?${
				teamspaces?.childFolders(folder.id).length
					? ' The folders inside it are deleted too, and their documents go to Trash.'
					: ''
			}`,
			confirmLabel: 'Delete',
			danger: true
		});
		if (!ok) return;
		try {
			await deleteFolder(folder.id);
			toasts.success(`Deleted “${folder.name}”`);
			await refresh();
		} catch {
			toasts.error(`Couldn't delete “${folder.name}”`);
		}
	}

	function onDragStart(event: DragEvent, { kind, id }: MovedItem) {
		event.dataTransfer?.setData(kind === 'folder' ? 'text/folder-id' : 'text/doc-id', id);
		if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
	}

	function draggedItem(event: DragEvent): MovedItem | null {
		const folder = event.dataTransfer?.getData('text/folder-id');
		if (folder) return { kind: 'folder', id: folder };
		const id = event.dataTransfer?.getData('text/doc-id');
		return id ? { kind: 'document', id } : null;
	}

	// The rows of private folders lie in the Private section, which takes drops too.
	function allowDrop(event: DragEvent, target: string) {
		event.preventDefault();
		event.stopPropagation();
		dropTarget = target;
	}

	async function onDrop(event: DragEvent, destination: Destination) {
		event.preventDefault();
		event.stopPropagation();
		dropTarget = null;
		const item = draggedItem(event);
		if (!item || !teamspaces) return;
		if (await moveItem(item, destination, teamspaces, session.userId)) await refresh();
	}

	async function starDoc(doc: { id: string; title: string }) {
		await teamspaces?.toggleFavorite(doc as never);
	}

	async function trashDoc(id: string) {
		const { trashDocument } = await import('$lib/api/documents');
		await trashDocument(id);
		await refresh();
	}

	async function addChild(doc: Document) {
		const { createDocument } = await import('$lib/api/documents');
		await createAndOpen(async () => {
			const child = await createDocument(doc.workspace_id, '', doc.id);
			await refresh();
			return child;
		});
	}

	const privateRoots = $derived(
		documentTree.roots.filter(
			({ document }) => !document.teamspace_id && !document.folder_id && isOwn(document)
		)
	);
	const privateEmpty = $derived(
		privateRoots.length === 0 && (teamspaces?.foldersFor(null).length ?? 0) === 0
	);
</script>

<aside class="sidebar">
	<WorkspaceSwitcher {workspaceId} />

	{#if isMember}
		<div class="new-row">
			<button class="new" data-testid="new-document" onclick={() => newDocument()}>
				<span class="plus">＋</span> New document
			</button>
			<button
				class="new tmpl-btn"
				data-testid="new-from-template"
				title="New from template"
				aria-label="New from template"
				onclick={() => (templatePickerOpen = true)}>▤</button
			>
			<button
				class="new tmpl-btn"
				data-testid="import-document"
				title="Import Markdown, Word, PDF, CSV/Excel, or a Notion export"
				aria-label="Import Markdown, Word, PDF, CSV/Excel, or a Notion export"
				onclick={() => importInput?.click()}>⬆</button
			>
			<input
				bind:this={importInput}
				type="file"
				accept={IMPORT_ACCEPT}
				class="hidden-file"
				data-testid="import-file-input"
				onchange={onImportPick}
			/>
		</div>

		<button
			class="chat-btn search-btn"
			data-testid="open-search"
			onclick={() => commandPalette.open()}
		>
			<span aria-hidden="true">🔍</span> Search
			<kbd class="kbd">⌘K</kbd>
		</button>

		<button
			class="chat-btn"
			data-testid="open-workspace-chat"
			onclick={() => workspaceChatOpen.open()}
		>
			<span aria-hidden="true">💬</span> Chat with workspace
		</button>

		<button
			class="chat-btn"
			data-testid="open-meeting-notes"
			onclick={() => meetingNotesModal.open()}
		>
			<span aria-hidden="true">🎙️</span> Meeting notes
		</button>
	{/if}

	<NotificationsBell {workspaceId} variant="nav" />

	{#if teamspaces && teamspaces.favorites.length > 0}
		<nav class="section">
			<h2>Favorites</h2>
			{#each teamspaces.favorites as doc (doc.id)}
				<a
					class="row"
					class:active={page.url.pathname === docHref(doc)}
					href={docHref(doc)}
					data-testid="favorite-doc"
				>
					<span class="icon">★</span>
					<span class="title">{docTitles.titleOf(doc)}</span>
				</a>
			{/each}
		</nav>
	{/if}

	{#if teamspaces && (isMember || teamspaces.nodes.length > 0)}
		<nav class="section">
			<div class="section-head">
				<h2>Teamspaces</h2>
				{#if isMember}
					<button
						class="section-add"
						title="New teamspace"
						aria-label="New teamspace"
						data-testid="new-teamspace"
						onclick={() => (creatingTeamspace = !creatingTeamspace)}>＋</button
					>
				{/if}
			</div>

			{#if creatingTeamspace}
				<form class="inline-create" onsubmit={createTeamspace}>
					<!-- svelte-ignore a11y_autofocus -->
					<input
						class="input"
						placeholder="Teamspace name"
						bind:value={teamspaceName}
						autofocus
						data-testid="teamspace-name"
					/>
				</form>
			{/if}

			{#each teamspaces.nodes as node (node.teamspace.id)}
				<div class="branch">
					<div
						class="row group"
						class:drop-target={dropTarget === `ts:${node.teamspace.id}`}
						data-testid="teamspace-row"
						role="group"
						ondragover={(e) => allowDrop(e, `ts:${node.teamspace.id}`)}
						ondragleave={() => (dropTarget = null)}
						ondrop={(e) => onDrop(e, { teamspace: node.teamspace })}
						oncontextmenu={(e) => onContext(e, teamspaceMenu(node))}
					>
						<button
							class="disclosure"
							aria-label={node.expanded ? 'Collapse' : 'Expand'}
							onclick={() => teamspaces!.toggle(node.teamspace.id)}
							>{node.expanded ? '▾' : '▸'}</button
						>
						<span class="ts-icon">{node.teamspace.icon}</span>
						<span class="title" data-testid="teamspace-name-label">{node.teamspace.name}</span>
						<button
							class="row-add"
							title="New folder"
							aria-label="New folder"
							data-testid="teamspace-add-folder"
							onclick={() => newFolder(node.teamspace.id)}>📁</button
						>
						<button
							class="row-add"
							title="Add a page"
							aria-label="Add a page"
							data-testid="teamspace-add-page"
							onclick={() => newDocument(node.teamspace.id)}>＋</button
						>
						<button
							class="row-add"
							title="Teamspace actions"
							aria-label="Teamspace actions"
							data-testid="teamspace-menu"
							onclick={(e) => onKebab(e, teamspaceMenu(node))}>⋯</button
						>
					</div>
					{#if node.expanded}
						<div class="children">
							{@render folderList(teamspaces.foldersFor(node.teamspace.id), null)}
							{#each node.documents.filter((d) => !d.folder_id) as doc (doc.id)}
								{@render docRow(doc, 'teamspace-doc', true)}
							{:else}
								<p class="empty branch-empty">No pages yet</p>
							{/each}
						</div>
					{/if}
				</div>
			{:else}
				{#if !creatingTeamspace}
					<p class="empty" data-testid="no-teamspaces">No teamspaces yet</p>
				{/if}
			{/each}
		</nav>
	{/if}

	{#if isMember}
		<nav class="section">
			<div class="section-head">
				<h2>Collections</h2>
				<button
					class="section-add"
					title="New collection"
					aria-label="New collection"
					data-testid="new-collection"
					onclick={newCollection}>＋</button
				>
			</div>
			{#each collectionsVM?.collections ?? [] as collection (collection.id)}
				<a
					class="row"
					class:active={page.url.pathname === collectionHref(collection.id)}
					href={collectionHref(collection.id)}
					data-testid="collection-row"
				>
					<span class="icon">▦</span>
					<span class="title">{collection.name}</span>
				</a>
			{:else}
				<p class="empty" data-testid="no-collections">No collections yet</p>
			{/each}
		</nav>
	{/if}

	{#if isMember}
		<nav
			class="section grow"
			class:drop-target={dropTarget === 'private'}
			role="region"
			aria-label="Private"
			ondragover={(e) => allowDrop(e, 'private')}
			ondragleave={() => (dropTarget = null)}
			ondrop={(e) => onDrop(e, {})}
		>
			<div class="section-head">
				<h2>Private</h2>
				{#if teamspaces}
					<button
						class="section-add"
						title="New folder"
						aria-label="New private folder"
						data-testid="private-add-folder"
						onclick={() => newFolder(null)}>📁</button
					>
				{/if}
			</div>
			<div class="tree" data-testid="document-tree">
				{#if teamspaces}
					{@render folderList(teamspaces.foldersFor(null), null)}
				{/if}
				{#each privateRoots as node (node.document.id)}
					<TreeItem {node} {teamspaces} />
				{/each}
				{#if privateEmpty}
					<p class="empty">Nothing private yet</p>
				{/if}
			</div>
		</nav>
	{/if}

{#snippet folderList(folders: FolderNode[], shared: Shared)}
	{#each folders as fn (fn.folder.id)}
		{@const inside = teamspaces?.childFolders(fn.folder.id) ?? []}
		<div class="branch">
			<div
				class="row group"
				class:drop-target={dropTarget === `folder:${fn.folder.id}`}
				data-testid="folder-row"
				role="group"
				ondragover={(e) => allowDrop(e, `folder:${fn.folder.id}`)}
				ondragleave={() => (dropTarget = null)}
				ondrop={(e) => onDrop(e, { folder: fn.folder })}
				draggable="true"
				ondragstart={(e) => onDragStart(e, { kind: 'folder', id: fn.folder.id })}
				oncontextmenu={(e) => onContext(e, folderMenu(fn, shared))}
			>
				<button
					class="disclosure"
					aria-label={fn.expanded ? 'Collapse' : 'Expand'}
					onclick={() => teamspaces!.toggleFolder(fn.folder.id)}
					>{fn.expanded ? '▾' : '▸'}</button
				>
				<span class="ts-icon folder-icon">📁</span>
				<span class="title" data-testid="folder-name">{fn.folder.name}</span>
				{#if mayEdit(shared)}
					<button
						class="row-add"
						title="Add a page"
						aria-label="Add a page to folder"
						data-testid="folder-add-page"
						onclick={() => newDocumentInFolder(fn.folder)}>＋</button
					>
				{/if}
				<button
					class="row-add"
					title="Folder actions"
					aria-label="Folder actions"
					data-testid="folder-menu"
					onclick={(e) => onKebab(e, folderMenu(fn, shared))}>⋯</button
				>
			</div>
			{#if fn.expanded}
				<div class="children">
					{#each inside as child (child.folder.id)}
						{@render folderList([child], inShared(child.folder, shared))}
					{/each}
					{#each fn.documents as doc (doc.id)}
						{@render docRow(doc, 'folder-doc', mayEdit(shared))}
					{/each}
					{#if inside.length === 0 && fn.documents.length === 0}
						<p class="empty branch-empty">No pages yet</p>
					{/if}
				</div>
			{/if}
		</div>
	{/each}
{/snippet}

{#snippet docRow(doc: Document, testid: string, editable: boolean)}
	<div
		class="row doc"
		class:active={page.url.pathname === docHref(doc)}
		role="listitem"
		draggable="true"
		ondragstart={(e) => onDragStart(e, { kind: 'document', id: doc.id })}
	>
		<span class="caret-spacer" aria-hidden="true"></span>
		<a class="doc-link" href={docHref(doc)} data-testid={testid}>
			<span class="icon">▤</span>
			<span class="title">{docTitles.titleOf(doc)}</span>
		</a>
		<button
			class="row-add"
			title={teamspaces?.isFavorite(doc.id) ? 'Unfavourite' : 'Favourite'}
			aria-label="Favourite"
			data-testid="doc-star"
			onclick={() => starDoc(doc)}>{teamspaces?.isFavorite(doc.id) ? '★' : '☆'}</button
		>
		{#if editable}
			<button
				class="row-add"
				title="Add child document"
				aria-label="Add child document"
				data-testid="doc-add-child"
				onclick={() => addChild(doc)}>＋</button
			>
			<button
				class="row-add danger"
				title="Move to trash"
				aria-label="Move to trash"
				data-testid="doc-trash"
				onclick={() => trashDoc(doc.id)}>🗑</button
			>
		{/if}
	</div>
{/snippet}

	<!-- Folders and documents reachable only through a share: they belong to a
	     workspace or teamspace the user is not a member of, or to the private space
	     of someone else, so they cannot appear in the tree above. -->
	{#if teamspaces && (!isMember || teamspaces.shared.length + teamspaces.sharedFolders.length > 0)}
		<nav class="section" class:grow={!isMember} aria-label="Shared with me">
			<h2>Shared with me</h2>
			{#each teamspaces.sharedFolders as { node, role } (node.folder.id)}
				{@render folderList([node], { role, container: null })}
			{/each}
			{#each teamspaces.shared as doc (doc.id)}
				<a
					class="row"
					class:active={page.url.pathname === docHref(doc)}
					href={docHref(doc)}
					data-testid="shared-doc"
				>
					<span class="icon">👤</span>
					<span class="title">{docTitles.titleOf(doc)}</span>
				</a>
			{/each}
			{#if teamspaces.shared.length + teamspaces.sharedFolders.length === 0}
				<p class="empty" data-testid="nothing-shared">Nothing is shared with you</p>
			{/if}
		</nav>
	{/if}

	{#if documentTree.trash.length > 0}
		<nav class="section trash">
			<div class="section-head">
				<h2><span class="trash-icon" aria-hidden="true">🗑</span> Trash</h2>
				<div class="trash-actions">
					<button
						class="mini"
						title="Restore all documents"
						data-testid="trash-restore-all"
						onclick={restoreAllTrash}>Restore all</button
					>
					<button
						class="mini danger"
						title="Delete all permanently"
						data-testid="trash-empty"
						onclick={emptyTrash}>Delete all</button
					>
				</div>
			</div>
			<div class="trash-list">
				{#each documentTree.trash as doc (doc.id)}
					<div class="trash-row" data-testid="trash-doc">
						<span class="title">{doc.title || 'Untitled'}</span>
						<button data-testid="trash-restore" onclick={() => documentTree.restore(doc.id)}
							>Restore</button
						>
						<button
							class="danger"
							data-testid="trash-purge"
							title="Delete permanently"
							onclick={() => confirmPurge(doc.id, doc.title)}>Delete</button
						>
					</div>
				{/each}
			</div>
		</nav>
	{/if}

	<footer class="footer">
		<button class="foot-btn" onclick={() => settingsModal.open()} data-testid="open-settings">
			⚙ Settings &amp; connectors
		</button>
		<button class="foot-btn" onclick={signOut} data-testid="sign-out">↩ Sign out</button>
	</footer>
</aside>

{#if membersFor}
	<TeamspaceMembersDialog
		teamspaceId={membersFor.teamspace.id}
		teamspaceName={membersFor.teamspace.name}
		onclose={() => (membersFor = null)}
	/>
{/if}

{#if shareAccess}
	<ShareDialog access={shareAccess} onclose={() => (shareAccess = null)} />
{/if}

{#if templatePickerOpen}
	<TemplatePicker {workspaceId} onclose={() => (templatePickerOpen = false)} />
{/if}

{#if menu}
	<ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}

<style>
	.sidebar {
		display: flex;
		flex-direction: column;
		width: 248px;
		min-width: 248px;
		height: 100vh;
		background: var(--bg0);
		border-right: 1px solid var(--line);
		padding: 10px;
		overflow: hidden;
	}
	.new-row {
		display: flex;
		align-items: center;
		gap: 4px;
		margin: 8px 0;
	}
	.new {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: 1;
		padding: 6px 8px;
		border-radius: var(--r-control);
		color: var(--acc-strong);
		font-weight: 500;
	}
	.new:hover {
		background: var(--accbg);
	}
	.tmpl-btn {
		flex: 0 0 auto;
		justify-content: center;
		padding: 6px 9px;
	}
	.hidden-file {
		display: none;
	}
	.chat-btn {
		display: flex;
		align-items: center;
		gap: 6px;
		width: 100%;
		padding: 6px 8px;
		margin-bottom: 4px;
		border-radius: var(--r-control);
		color: var(--tx2);
		font-weight: 500;
		text-align: left;
	}
	.chat-btn:hover {
		background: var(--bg2);
		color: var(--tx);
	}
	.search-btn {
		align-items: center;
	}
	.kbd {
		margin-left: auto;
		font-size: 11px;
		font-family: inherit;
		color: var(--tx3);
		border: 1px solid var(--line);
		border-radius: 4px;
		padding: 1px 5px;
	}
	.plus {
		font-size: 12px;
	}
	.section {
		margin-top: 8px;
		overflow-y: auto;
		flex-shrink: 0;
	}
	.section.grow {
		flex: 1;
		min-height: 60px;
	}
	.section-head {
		display: flex;
		align-items: center;
		justify-content: space-between;
	}
	.section h2 {
		margin: 6px;
		font-size: 10px;
		font-weight: 600;
		letter-spacing: 0.08em;
		text-transform: uppercase;
		color: var(--tx3);
	}
	.section-add,
	.row-add {
		color: var(--tx3);
		padding: 2px 6px;
		border-radius: 4px;
		font-size: 12px;
	}
	.section-add:hover,
	.row-add:hover {
		background: var(--bg2);
		color: var(--tx);
	}
	.row {
		position: relative;
		display: flex;
		align-items: center;
		gap: 6px;
		padding: 4px 6px;
		border-radius: var(--r-control);
		color: var(--tx);
		text-decoration: none;
		min-width: 0;
	}
	.row:hover {
		background: var(--bg2);
	}
	.row.active {
		background: var(--accbg);
		color: var(--acc-strong);
		font-weight: 500;
	}
	/* Accent spine on the active page — a 2px bar hugging the left edge,
	 * sitting against the guide rail of its nesting level. */
	.row.active::before {
		content: '';
		position: absolute;
		left: -1.5px;
		top: 5px;
		bottom: 5px;
		width: 2px;
		border-radius: 2px;
		background: var(--acc);
	}
	/* Structural nesting: each expanded node's children step in by one level
	 * and draw a vertical guide rail connecting siblings. Depth composes
	 * automatically through the nested .children wrappers. */
	.children {
		margin-left: 15px;
		border-left: 1.5px solid var(--rail);
	}
	/* Row actions declutter to hover / keyboard focus only. Kept in the DOM
	 * and reachable: focusing the row (disclosure or doc link) reveals them. */
	.row.group .row-add {
		display: none;
	}
	.row.group:hover .row-add,
	.row.group:focus-within .row-add {
		display: inline-flex;
	}
	.disclosure,
	.caret-spacer {
		flex: 0 0 auto;
		width: 20px;
		color: var(--tx2);
		font-size: 13px;
		line-height: 1;
	}
	.disclosure:hover {
		color: var(--tx);
	}
	.drop-target {
		outline: 2px dashed var(--acc);
		outline-offset: -2px;
		border-radius: var(--r-control);
	}
	.row.doc {
		display: flex;
		align-items: center;
	}
	.row.doc .doc-link {
		display: flex;
		align-items: center;
		gap: 6px;
		flex: 1;
		min-width: 0;
	}
	.row.doc .row-add {
		display: none;
	}
	.row.doc:hover .row-add,
	.row.doc:focus-within .row-add {
		display: inline-flex;
	}
	.row-add.danger:hover {
		color: var(--rose);
	}
	.row.doc {
		cursor: grab;
	}
	.ts-icon {
		display: grid;
		place-items: center;
		width: 16px;
		height: 16px;
		border-radius: 4px;
		background: var(--rose);
		color: #fff;
		font-size: 9px;
		font-weight: 700;
	}
	/* Folders use the plain emoji glyph, not the teamspace badge chip. */
	.ts-icon.folder-icon {
		background: none;
		color: inherit;
		font-size: 12px;
	}
	.icon {
		color: var(--tx3);
		font-size: 11px;
	}
	.title {
		flex: 1;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.inline-create {
		padding: 2px 6px 6px;
	}
	.inline-create .input {
		width: 100%;
		font-size: 12px;
	}
	.empty {
		margin: 4px 6px;
		color: var(--tx3);
	}
	.empty.branch-empty {
		margin: 4px 6px 4px 12px;
	}
	.trash h2 {
		display: flex;
		align-items: center;
		gap: 5px;
	}
	.trash-icon {
		font-size: 11px;
	}
	.trash-actions {
		display: flex;
		gap: 4px;
	}
	.mini {
		font-size: 10px;
		font-weight: 500;
		padding: 2px 6px;
		border-radius: 5px;
		color: var(--acc-strong);
	}
	.mini:hover {
		background: var(--accbg);
	}
	.mini.danger {
		color: var(--rose);
	}
	.mini.danger:hover {
		background: var(--aibg, var(--bg2));
	}
	/* Cap the trash list and let it scroll, so a large trash never pushes the
	 * footer off-screen or breaks the sidebar layout. */
	.trash-list {
		max-height: 168px;
		overflow-y: auto;
	}
	.trash-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 3px 6px;
		color: var(--tx2);
	}
	.trash-row .title {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.trash-row button {
		color: var(--acc-strong);
		font-size: 11px;
	}
	.trash-row button.danger {
		color: var(--rose);
	}
	.footer {
		margin-top: auto;
		border-top: 1px solid var(--line);
		padding-top: 8px;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	.foot-btn {
		text-align: left;
		padding: 5px 6px;
		border-radius: var(--r-control);
		color: var(--tx2);
		text-decoration: none;
		display: block;
	}
	.foot-btn:hover {
		background: var(--bg2);
		color: var(--tx);
	}
</style>
