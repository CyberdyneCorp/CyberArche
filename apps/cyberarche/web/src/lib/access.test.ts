import { describe, expect, it } from 'vitest';

import type { ShareRole } from '$lib/api/sharing';
import { canAnnotate, canComment, canEdit } from './access';

describe('access levels', () => {
	it.each([
		[null, false, false, false],
		['viewer', false, false, false],
		['commenter', true, false, false],
		['annotator', true, true, false],
		['editor', true, true, true],
		['owner', true, true, true],
		['from-a-newer-server', false, false, false]
	])('%s: comment %s, annotate %s, edit %s', (role, comment, annotate, edit) => {
		expect(canComment(role as ShareRole | null)).toBe(comment);
		expect(canAnnotate(role as ShareRole | null)).toBe(annotate);
		expect(canEdit(role as ShareRole | null)).toBe(edit);
	});
});
