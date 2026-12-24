import { del, get, post } from './http';
import type { Document } from './documents';
import type { FolderWithRole } from './folders';

export type ShareRole = 'owner' | 'editor' | 'annotator' | 'commenter' | 'viewer';
export type SharePermission = 'view' | 'comment' | 'edit';

export interface ShareLink {
	id: string;
	document_id: string;
	permission: SharePermission;
	created_at: string;
	expires_at: string | null;
	revoked: boolean;
}

/** A role that a person was given on one document or folder. */
export interface AccessGrant {
	user_id: string;
	role: ShareRole;
	granted_at: string;
}

/** One thing that gives a person access. The name is null when the caller may not
 * read that place, and for links. */
export interface AccessSource {
	kind: 'workspace' | 'teamspace' | 'folder' | 'document' | 'private_owner' | 'link';
	id: string;
	name: string | null;
	role: ShareRole;
}

/** A person with access; the role is the strongest of the sources. */
export interface PersonAccess {
	user_id: string;
	role: ShareRole;
	sources: AccessSource[];
}

export interface Comment {
	id: string;
	block_id: string;
	author_id: string;
	body: string;
	created_at: string;
	resolved: boolean;
}

export const inviteToWorkspace = (workspaceId: string, userId: string, role: ShareRole) =>
	post(`/api/v1/workspaces/${workspaceId}/invites`, { user_id: userId, role });

/** What can be shared with a person: a document, or a folder with everything in it. */
export interface ShareTarget {
	kind: 'document' | 'folder';
	id: string;
}

const urlOf = ({ kind, id }: ShareTarget) => `/api/v1/${kind}s/${id}`;

/** Grants the role, replacing the one the user was already given there. */
export const grantAccess = (target: ShareTarget, userId: string, role: ShareRole) =>
	post<AccessGrant>(`${urlOf(target)}/grants`, { user_id: userId, role });

export const listGrants = (target: ShareTarget) => get<AccessGrant[]>(`${urlOf(target)}/grants`);

export const removeGrant = (target: ShareTarget, userId: string) =>
	del<void>(`${urlOf(target)}/grants/${encodeURIComponent(userId)}`);

/** Everyone with access, and from where. For owners in its organization. */
export const listAccess = (target: ShareTarget) =>
	get<PersonAccess[]>(`${urlOf(target)}/access`);

export const createShareLink = (documentId: string, permission: SharePermission) =>
	post<ShareLink>(`/api/v1/documents/${documentId}/share-links`, { permission });

export const listShareLinks = (documentId: string) =>
	get<ShareLink[]>(`/api/v1/documents/${documentId}/share-links`);

export const revokeShareLink = (documentId: string, linkId: string) =>
	del<ShareLink>(`/api/v1/documents/${documentId}/share-links/${linkId}`);

/** Opens a link for the caller, who then has its permission on the document. */
export const openShareLink = (linkId: string) =>
	post<{ document_id: string; title: string }>(`/api/v1/share-links/${linkId}/open`);

export const addComment = (documentId: string, blockId: string, body: string) =>
	post<Comment>(`/api/v1/documents/${documentId}/comments`, { block_id: blockId, body });

export const listComments = (documentId: string) =>
	get<Comment[]>(`/api/v1/documents/${documentId}/comments`);

export const resolveComment = (documentId: string, commentId: string) =>
	post<Comment>(`/api/v1/documents/${documentId}/comments/${commentId}/resolve`);

/** Documents reachable only through a document-level grant or a usable link
 * (permissions-sharing spec: shared-with-me listing). */
export const listSharedWithMe = () => get<Document[]>('/api/v1/shared');

/** The topmost folders reachable only through a folder grant. */
export const listSharedFolders = () => get<FolderWithRole[]>('/api/v1/shared/folders');
