/** A copy of a document that follows it but is never sent.
 *
 * Some blocks write to the document as they open (a whiteboard fills its map from
 * the saved scene). For a reader they do so here, so that nothing the server would
 * refuse gets into the shared document. */

import * as Y from 'yjs';

export interface Replica {
	doc: Y.Doc;
	stop(): void;
}

export function replicaOf(source: Y.Doc): Replica {
	const doc = new Y.Doc();
	// Concurrent values of one map key are ordered by client id and the highest
	// wins: with the lowest id, what is written here always gives way to `source`.
	doc.clientID = 0;
	const follow = (update: Uint8Array) => Y.applyUpdate(doc, update);
	follow(Y.encodeStateAsUpdate(source));
	source.on('update', follow);
	return { doc, stop: () => source.off('update', follow) };
}
