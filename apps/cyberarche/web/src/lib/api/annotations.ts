import { del, get, patch, post } from './http';

export const ANNOTATION_COLOURS = ['yellow', 'green', 'blue', 'pink'] as const;
export type AnnotationColour = (typeof ANNOTATION_COLOURS)[number];

/** Where the selected text was. Offsets count Unicode code points of the block's
 * stored text, inline markup included. */
export interface Anchor {
	block_id: string;
	start: number;
	end: number;
	quote: string;
	prefix: string;
	suffix: string;
}

export interface Annotation {
	id: string;
	document_id: string;
	author_id: string;
	anchor: Anchor;
	colour: AnnotationColour;
	note: string | null;
	created_at: string;
	updated_at: string;
}

/** What is left out stays as it is; a note of null removes it. */
export interface AnnotationChanges {
	anchor?: Anchor;
	colour?: AnnotationColour;
	note?: string | null;
}

const annotationsOf = (documentId: string) => `/api/v1/documents/${documentId}/annotations`;

export const listAnnotations = (documentId: string) => get<Annotation[]>(annotationsOf(documentId));

export const createAnnotation = (
	documentId: string,
	annotation: { anchor: Anchor; colour: AnnotationColour; note: string | null }
) => post<Annotation>(annotationsOf(documentId), annotation);

export const changeAnnotation = (documentId: string, id: string, changes: AnnotationChanges) =>
	patch<Annotation>(`${annotationsOf(documentId)}/${id}`, changes);

export const deleteAnnotation = (documentId: string, id: string) =>
	del<void>(`${annotationsOf(documentId)}/${id}`);
