/** Comments on one document (permissions-sharing spec 11.7). */

import { untrack } from 'svelte';

import { addComment, listComments, resolveComment, type Comment } from '$lib/api/sharing';

export function createSharing(documentId: string) {
	let comments = $state<Comment[]>([]);
	let error = $state<string | null>(null);

	async function guard(action: () => Promise<void>): Promise<void> {
		error = null;
		try {
			await action();
		} catch (err) {
			error = (err as Error).message;
		}
	}

	return {
		documentId,
		get comments() {
			return comments;
		},
		get error() {
			return error;
		},
		commentsFor(blockId: string): Comment[] {
			return comments.filter((c) => c.block_id === blockId && !c.resolved);
		},

		/** Views load from effects, and a request reads the access token. Tracked,
		 * each token refresh would load again. */
		async load() {
			await untrack(() =>
				guard(async () => {
					comments = await listComments(documentId);
				})
			);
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
