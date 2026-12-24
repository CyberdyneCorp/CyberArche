import { describe, expect, it } from 'vitest';

import { nextPath, signInPath } from './redirect';

const after = (query: string) => nextPath(new URL(`https://arche.test/signin${query}`));

describe('where to go after signing in', () => {
	it('returns to the page that asked for it', () => {
		expect(after(signInPath('/share/abc?x=1').slice('/signin'.length))).toBe('/share/abc?x=1');
	});

	it.each(['', '?next=', '?next=https://evil.test/', '?next=//evil.test', '?next=/%5Cevil.test', '?next=javascript:alert(1)', '?next=http://['])(
		'goes home with %j',
		(query) => expect(after(query)).toBe('/')
	);
});
