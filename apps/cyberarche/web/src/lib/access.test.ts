import { describe, expect, it } from 'vitest';

import type { ShareRole } from '$lib/api/sharing';
import { canComment, canEdit } from './access';

describe('access levels', () => {
	it.each([
		[null, false, false],
		['viewer', false, false],
		['commenter', true, false],
		['annotator', true, false],
		['editor', true, true],
		['owner', true, true],
		['from-a-newer-server', false, false]
	])('%s: comment %s, edit %s', (role, comment, edit) => {
		expect(canComment(role as ShareRole | null)).toBe(comment);
		expect(canEdit(role as ShareRole | null)).toBe(edit);
	});
});
