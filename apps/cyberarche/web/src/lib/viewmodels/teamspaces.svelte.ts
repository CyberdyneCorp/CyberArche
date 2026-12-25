/** Teamspaces + favourites ViewModel (teamspaces / favorites specs).
 * Backs the sidebar's Favorites and Teamspaces sections. */

import { createDocument, type Document } from '$lib/api/documents';
import {
	createFolder,
	folderChildren,
	folderDocuments,
	listFolders,
	listPrivate,
	type Folder,
	type FolderWithRole
} from '$lib/api/folders';
import { ApiError } from '$lib/api/http';
import { listSharedFolders, listSharedWithMe, type ShareRole } from '$lib/api/sharing';
import {
	addFavorite,
	createTeamspace,
	listFavorites,
	listTeamspaces,
	removeFavorite,
	teamspaceDocuments,
	type Teamspace
} from '$lib/api/teamspaces';
import { session } from './session.svelte';

export interface TeamspaceNode {
	teamspace: Teamspace;
	documents: Document[];
	expanded: boolean;
	loaded: boolean;
}

/** A folder shared with the caller, whose role also covers what is inside. */
export interface SharedFolder {
	node: FolderNode;
	role: ShareRole;
}

export interface FolderNode {
	folder: Folder;
	documents: Document[];
	expanded: boolean;
	loaded: boolean;
}

/** The private space lists what the caller owns. Items of others that they can open
 * are found under "Shared with me". */
export const isOwn = (item: { owner_id?: string | null }) =>
	item.owner_id == null || item.owner_id === session.userId;

/** The private documents of a workspace, or none for someone without a role in it. */
async function listOwn(workspaceId: string): Promise<Document[]> {
	try {
		return await listPrivate(workspaceId);
	} catch (error) {
		if (error instanceof ApiError && error.status === 403) return [];
		throw error;
	}
}

export function createTeamspaces(workspaceId: string) {
	let nodes = $state<TeamspaceNode[]>([]);
	let favorites = $state<Document[]>([]);
	let shared = $state<Document[]>([]);
	let privateDocs = $state<Document[]>([]);
	let folderNodes = $state<FolderNode[]>([]);
	let sharedFolders = $state<FolderWithRole[]>([]);
	let error = $state<string | null>(null);

	const folderIds = $derived(new Set(folderNodes.map((n) => n.folder.id)));
	const favoriteIds = $derived(new Set(favorites.map((d) => d.id)));

	/** The list of the workspace has all its folders. For a shared folder of another
	 * workspace, the ones inside are asked for when it is opened. */
	const childrenElsewhere = async (folder: Folder): Promise<Folder[]> =>
		folder.workspace_id === workspaceId ? [] : folderChildren(folder.id);

	/** Nodes for `folders`; those that were loaded before are read again. */
	async function toNodes(
		folders: Folder[],
		before: Map<string, FolderNode>
	): Promise<FolderNode[]> {
		const nested = await Promise.all(
			folders.map(async (folder): Promise<FolderNode[]> => {
				const prev = before.get(folder.id);
				const expanded = prev?.expanded ?? false;
				if (!prev?.loaded) return [{ folder, documents: [], expanded, loaded: false }];
				const [documents, inside] = await Promise.all([
					folderDocuments(folder.id),
					childrenElsewhere(folder)
				]);
				const node = { folder, documents, expanded, loaded: true };
				return [node, ...(await toNodes(inside, before))];
			})
		);
		return nested.flat();
	}

	/** Whether a folder has its place at the top of its section. */
	const isTopmost = ({ folder }: FolderNode) =>
		folder.parent_folder_id === null || !folderIds.has(folder.parent_folder_id);

	async function addFolder(create: () => Promise<Folder>): Promise<Folder | null> {
		error = null;
		try {
			const folder = await create();
			folderNodes = [...folderNodes, { folder, documents: [], expanded: false, loaded: false }];
			return folder;
		} catch (err) {
			error = (err as Error).message;
			return null;
		}
	}

	const vm = {
		get nodes() {
			return nodes;
		},
		get favorites() {
			return favorites;
		},
		/** Documents reachable only through a document-level grant or a usable link. */
		get shared() {
			return shared;
		},
		/** The caller's own private (teamspace-less, folderless) documents. */
		get private() {
			return privateDocs;
		},
		/** Top-level folders in a scope: a teamspace id, or null for private. */
		foldersFor(teamspaceId: string | null): FolderNode[] {
			return folderNodes.filter(
				(n) =>
					n.folder.teamspace_id === teamspaceId &&
					isTopmost(n) &&
					(teamspaceId !== null || isOwn(n.folder))
			);
		},
		/** The topmost folders reachable only through a share. */
		get sharedFolders(): SharedFolder[] {
			return sharedFolders.flatMap(({ id, role }) => {
				const node = folderNodes.find((n) => n.folder.id === id);
				return node ? [{ node, role }] : [];
			});
		},
		childFolders(folderId: string): FolderNode[] {
			return folderNodes.filter((n) => n.folder.parent_folder_id === folderId);
		},
		folderName(folderId: string): string | undefined {
			return folderNodes.find((n) => n.folder.id === folderId)?.folder.name;
		},
		teamspaceName(teamspaceId: string): string | undefined {
			return nodes.find((n) => n.teamspace.id === teamspaceId)?.teamspace.name;
		},
		get error() {
			return error;
		},
		isFavorite(documentId: string): boolean {
			return favoriteIds.has(documentId);
		},

		async load() {
			const [teamspaces, favs, sharedDocs, sharedTop, priv, folders] = await Promise.all([
				listTeamspaces(workspaceId),
				listFavorites(),
				listSharedWithMe(),
				listSharedFolders(),
				listOwn(workspaceId),
				listFolders(workspaceId)
			]);
			// Preserve expansion across reloads, and refresh the documents of any
			// node already expanded so a move shows up without collapsing the tree.
			const prevTs = new Map(nodes.map((n) => [n.teamspace.id, n]));
			nodes = await Promise.all(
				teamspaces.map(async (teamspace) => {
					const prev = prevTs.get(teamspace.id);
					if (prev?.loaded) {
						return {
							teamspace,
							documents: await teamspaceDocuments(teamspace.id),
							expanded: prev.expanded,
							loaded: true
						};
					}
					return { teamspace, documents: [], expanded: prev?.expanded ?? false, loaded: false };
				})
			);
			favorites = favs;
			shared = sharedDocs;
			privateDocs = priv;
			sharedFolders = sharedTop;
			const known = new Set(folders.map((folder) => folder.id));
			folderNodes = await toNodes(
				[...folders, ...sharedTop.filter((folder) => !known.has(folder.id))],
				new Map(folderNodes.map((n) => [n.folder.id, n]))
			);
		},

		async toggleFolder(folderId: string) {
			const node = folderNodes.find((n) => n.folder.id === folderId);
			if (!node) return;
			node.expanded = !node.expanded;
			if (!node.expanded || node.loaded) return;
			const inside = await childrenElsewhere(node.folder);
			await vm.reloadFolder(folderId);
			const added = inside.filter((folder) => !folderIds.has(folder.id));
			folderNodes = [...folderNodes, ...(await toNodes(added, new Map()))];
		},

		/** Create a folder in a teamspace, or in the private space. */
		async createFolder(name: string, teamspaceId: string | null): Promise<Folder | null> {
			return addFolder(() => createFolder(workspaceId, name, teamspaceId));
		},

		/** Create a folder inside another, which is opened to show it. */
		async createSubfolder(name: string, parent: Folder): Promise<Folder | null> {
			const folder = await addFolder(() =>
				createFolder(parent.workspace_id, name, null, parent.id)
			);
			const node = folderNodes.find((n) => n.folder.id === parent.id);
			if (folder && node && !node.expanded) await vm.toggleFolder(parent.id);
			return folder;
		},

		/** Create an empty document in a folder. */
		async createDocumentIn(folder: Folder): Promise<Document> {
			const { workspace_id, id } = folder;
			const document = await createDocument(workspace_id, '', undefined, undefined, id);
			await vm.reloadFolder(id);
			return document;
		},

		async reloadFolder(folderId: string) {
			const node = folderNodes.find((n) => n.folder.id === folderId);
			if (!node) return;
			node.documents = await folderDocuments(folderId);
			node.loaded = true;
		},

		async toggle(teamspaceId: string) {
			const node = nodes.find((n) => n.teamspace.id === teamspaceId);
			if (!node) return;
			node.expanded = !node.expanded;
			if (node.expanded && !node.loaded) {
				node.documents = await teamspaceDocuments(teamspaceId);
				node.loaded = true;
			}
		},

		async create(name: string): Promise<Teamspace | null> {
			error = null;
			try {
				const teamspace = await createTeamspace(workspaceId, name);
				nodes = [
					...nodes,
					{ teamspace, documents: [], expanded: true, loaded: true }
				];
				return teamspace;
			} catch (err) {
				error = (err as Error).message;
				return null;
			}
		},

		/** Refresh a teamspace's documents (after creating one inside it). */
		async reload(teamspaceId: string) {
			const node = nodes.find((n) => n.teamspace.id === teamspaceId);
			if (!node) return;
			node.documents = await teamspaceDocuments(teamspaceId);
			node.loaded = true;
		},

		async toggleFavorite(document: Document) {
			if (vm.isFavorite(document.id)) {
				await removeFavorite(document.id);
				favorites = favorites.filter((d) => d.id !== document.id);
			} else {
				await addFavorite(document.id);
				favorites = [...favorites, document];
			}
		}
	};
	return vm;
}

export type TeamspacesVM = ReturnType<typeof createTeamspaces>;
