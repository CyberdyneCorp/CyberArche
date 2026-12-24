import { describe, expect, it } from 'vitest';
import * as Y from 'yjs';

import { replicaOf } from './replica';

describe('replicaOf', () => {
	it('starts as a copy, follows the source, and keeps its own writes to itself', () => {
		const source = new Y.Doc();
		source.getMap('m').set('a', 1);
		const { doc, stop } = replicaOf(source);
		expect(doc.getMap('m').toJSON()).toEqual({ a: 1 });

		doc.getMap('m').set('mine', true);
		source.getMap('m').set('b', 2);
		expect(doc.getMap('m').toJSON()).toEqual({ a: 1, b: 2, mine: true });
		expect(source.getMap('m').toJSON()).toEqual({ a: 1, b: 2 });

		stop();
		source.getMap('m').set('c', 3);
		expect(doc.getMap('m').has('c')).toBe(false);
	});

	it('gives way to the source on a key written on both sides', () => {
		const source = new Y.Doc();
		const { doc } = replicaOf(source);
		doc.getMap('m').set('k', 'saved copy');

		source.getMap('m').set('k', 'current');

		expect(doc.getMap('m').get('k')).toBe('current');
	});
});
