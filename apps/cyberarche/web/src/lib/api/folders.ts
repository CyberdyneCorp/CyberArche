/** Folders + private documents (add-folders-and-private). */
import { del, get, patch, post } from './http';
import type { Document } from './documents';
import type { PersonAccess } from './sharing';

export interface Folder {
	id: string;
	workspace_id: string;
	name: string;
	teamspace_id: string | null;
	parent_folder_id: string | null;
	created_by: string;
	created_at: string;
	/** Whose private folder it is; null in a teamspace. */
	owner_id?: string | null;
}

export const listFolders = (workspaceId: string) =>
	get<Folder[]>(`/api/v1/workspaces/${workspaceId}/folders`);

export const createFolder = (
	workspaceId: string,
	name: string,
	teamspaceId?: string | null,
	parentFolderId?: string | null
) =>
	post<Folder>(`/api/v1/workspaces/${workspaceId}/folders`, {
		name,
		teamspace_id: teamspaceId ?? null,
		parent_folder_id: parentFolderId ?? null
	});

export const renameFolder = (folderId: string, name: string) =>
	patch<Folder>(`/api/v1/folders/${folderId}`, { name });

export const getFolder = (folderId: string) => get<Folder>(`/api/v1/folders/${folderId}`);

/** Moves a folder with everything in it. Without a place it goes to the caller's
 * private space. */
export const moveFolder = (
	folderId: string,
	place: { parent_folder_id?: string; teamspace_id?: string }
) => post<Folder>(`/api/v1/folders/${folderId}/location`, place);

/** Who has access, and from where. For owners only. */
export const listFolderAccess = (folderId: string) =>
	get<PersonAccess[]>(`/api/v1/folders/${folderId}/access`);

export const deleteFolder = (folderId: string) => del<void>(`/api/v1/folders/${folderId}`);

export const folderDocuments = (folderId: string) =>
	get<Document[]>(`/api/v1/folders/${folderId}/documents`);

export const placeInFolder = (documentId: string, folderId: string | null) =>
	post<Document>(`/api/v1/documents/${documentId}/location`, { folder_id: folderId });

export const moveToTeamspace = (documentId: string, teamspaceId: string) =>
	post<Document>(`/api/v1/documents/${documentId}/location`, { teamspace_id: teamspaceId });

export const moveToPrivate = (documentId: string) =>
	post<Document>(`/api/v1/documents/${documentId}/location`, {});

export const listPrivate = (workspaceId: string) =>
	get<Document[]>(`/api/v1/workspaces/${workspaceId}/private`);
