/** Sharing ViewModel (permissions-sharing spec 11.7): who has access to one
 * document (grants and links), and its comments. */

import { untrack } from 'svelte';

import { ApiError } from '$lib/api/http';
import { accessErrorMessage } from '$lib/api/orgUsers';
import {
	addComment,
	createShareLink,
	grantOnDocument,
	listComments,
	listDocumentGrants,
	listShareLinks,
	removeDocumentGrant,
	resolveComment,
	revokeShareLink,
	type Comment,
	type DocumentGrant,
	type ShareLink,
	type SharePermission,
	type ShareRole
} from '$lib/api/sharing';

export function createSharing(documentId: string) {
	let grants = $state<DocumentGrant[]>([]);
	let links = $state<ShareLink[]>([]);
	let comments = $state<Comment[]>([]);
	let error = $state<string | null>(null);
	let invited = $state<string | null>(null);
	let busy = $state(false);
	// null until the first answer: grants and links are readable by owners only.
	let canManage = $state<boolean | null>(null);

	async function guard<T>(action: () => Promise<T>): Promise<T | null> {
		error = null;
		try {
			return await action();
		} catch (err) {
			error = accessErrorMessage(err);
			return null;
		}
	}

	/** Leaves `error` alone on success, so a failed change stays visible. */
	async function refreshAccess(): Promise<void> {
		try {
			[grants, links] = await Promise.all([
				listDocumentGrants(documentId),
				listShareLinks(documentId)
			]);
			canManage = true;
		} catch (err) {
			if (err instanceof ApiError && err.status === 403) {
				canManage = false;
				grants = [];
				links = [];
				return;
			}
			error = (err as Error).message;
		}
	}

	/** Refreshes after a failure too: the list may be what was out of date. */
	async function changeGrants(action: () => Promise<unknown>): Promise<boolean> {
		invited = null;
		busy = true;
		const done = await guard(async () => {
			await action();
			return true;
		});
		await refreshAccess();
		busy = false;
		return done === true;
	}

	// Views load from effects, and a request reads the access token. Tracked, each
	// token refresh would load again and discard what the user is doing.
	return {
		documentId,
		get grants() {
			return grants;
		},
		get busy() {
			return busy;
		},
		/** Whether the caller owns the document; null while unknown. */
		get canManage() {
			return canManage;
		},
		get links() {
			return links;
		},
		get comments() {
			return comments;
		},
		get error() {
			return error;
		},
		get invited() {
			return invited;
		},
		commentsFor(blockId: string): Comment[] {
			return comments.filter((c) => c.block_id === blockId && !c.resolved);
		},

		async load() {
			await untrack(() =>
				guard(async () => {
					comments = await listComments(documentId);
				})
			);
		},

		/** Load the grants and links shown in the Share dialog. */
		async loadAccess() {
			error = null;
			invited = null;
			await untrack(refreshAccess);
		},

		async grant(userId: string, role: ShareRole): Promise<boolean> {
			const ok = await changeGrants(() => grantOnDocument(documentId, userId, role));
			if (ok) invited = userId;
			return ok;
		},

		async setRole(userId: string, role: ShareRole): Promise<boolean> {
			return changeGrants(() => grantOnDocument(documentId, userId, role));
		},

		async removeGrant(userId: string): Promise<boolean> {
			return changeGrants(() => removeDocumentGrant(documentId, userId));
		},

		async createLink(permission: SharePermission) {
			await guard(async () => {
				const link = await createShareLink(documentId, permission);
				links = [...links, link];
			});
		},

		async revokeLink(linkId: string) {
			await guard(async () => {
				const revoked = await revokeShareLink(documentId, linkId);
				links = links.map((l) => (l.id === linkId ? revoked : l));
			});
		},

		linkUrl(link: ShareLink): string {
			return `${location.origin}/share/${link.id}`;
		},

		async comment(blockId: string, body: string) {
			await guard(async () => {
				const created = await addComment(documentId, blockId, body);
				comments = [...comments, created];
			});
		},

		async resolve(commentId: string) {
			await guard(async () => {
				const resolved = await resolveComment(documentId, commentId);
				comments = comments.map((c) => (c.id === commentId ? resolved : c));
			});
		}
	};
}

export type SharingVM = ReturnType<typeof createSharing>;
