/** Levels of access to a document (permissions-sharing spec). The server decides
 * on every request; these checks only choose what the interface offers. */

import type { ShareRole } from '$lib/api/sharing';

/** What the levels are called on screen. */
export const ROLE_LABELS: Record<ShareRole, string> = {
	viewer: 'Read',
	commenter: 'Comment',
	annotator: 'Annotate',
	editor: 'Write',
	owner: 'Owner'
};

export const WEAKEST_FIRST: ShareRole[] = ['viewer', 'commenter', 'annotator', 'editor', 'owner'];

export const strongest = (roles: ShareRole[]): ShareRole =>
	roles.reduce((best, role) => (reaches(role, best) ? role : best));

function reaches(role: ShareRole | null, needed: ShareRole): boolean {
	// A role this version does not know has index -1 and allows nothing.
	return role !== null && WEAKEST_FIRST.indexOf(role) >= WEAKEST_FIRST.indexOf(needed);
}

export const canEdit = (role: ShareRole | null) => reaches(role, 'editor');
export const canAnnotate = (role: ShareRole | null) => reaches(role, 'annotator');
export const canComment = (role: ShareRole | null) => reaches(role, 'commenter');
