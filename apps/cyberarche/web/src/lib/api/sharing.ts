import { del, get, post } from './http';
import type { Document } from './documents';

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

/** An explicit role on one document. Access through a share link is separate
 * and never listed here. */
export interface DocumentGrant {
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

/** Grants the role, replacing the one the user already has on the document. */
export const grantOnDocument = (documentId: string, userId: string, role: ShareRole) =>
	post<DocumentGrant>(`/api/v1/documents/${documentId}/grants`, { user_id: userId, role });

export const listDocumentGrants = (documentId: string) =>
	get<DocumentGrant[]>(`/api/v1/documents/${documentId}/grants`);

export const removeDocumentGrant = (documentId: string, userId: string) =>
	del<void>(`/api/v1/documents/${documentId}/grants/${encodeURIComponent(userId)}`);

export const createShareLink = (documentId: string, permission: SharePermission) =>
	post<ShareLink>(`/api/v1/documents/${documentId}/share-links`, { permission });

export const listShareLinks = (documentId: string) =>
	get<ShareLink[]>(`/api/v1/documents/${documentId}/share-links`);

export const revokeShareLink = (documentId: string, linkId: string) =>
	del<ShareLink>(`/api/v1/documents/${documentId}/share-links/${linkId}`);

export const addComment = (documentId: string, blockId: string, body: string) =>
	post<Comment>(`/api/v1/documents/${documentId}/comments`, { block_id: blockId, body });

export const listComments = (documentId: string) =>
	get<Comment[]>(`/api/v1/documents/${documentId}/comments`);

export const resolveComment = (documentId: string, commentId: string) =>
	post<Comment>(`/api/v1/documents/${documentId}/comments/${commentId}/resolve`);

/** Documents reachable only through a document-level grant or a usable link
 * (permissions-sharing spec: shared-with-me listing). */
export const listSharedWithMe = () => get<Document[]>('/api/v1/shared');
