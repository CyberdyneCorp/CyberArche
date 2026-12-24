/** Images of documents (file-uploads spec). They are uploaded and read through the
 * document, so whoever can open it sees them, also without a workspace role. */
import { getBlob, postForm } from './http';

export interface UploadedFile {
	id: string;
	url: string;
	content_type: string;
}

export const uploadImage = (documentId: string, file: File) => {
	const form = new FormData();
	form.append('file', file);
	return postForm<UploadedFile>(`/api/v1/documents/${documentId}/files`, form);
};

const STORED = /^\/api\/v1\/workspaces\/[^/]+\/files\/([^/?]+)$/;

/** Reads a file by the workspace address that blocks store. The document serves it
 * only when its stored content refers to it, so members of the workspace fall back
 * to that address, for example for content that came from another workspace. */
export async function loadFile(documentId: string, url: string): Promise<Blob> {
	const stored = STORED.exec(url);
	if (!stored) return getBlob(url);
	try {
		return await getBlob(`/api/v1/documents/${documentId}/files/${stored[1]}`);
	} catch {
		return getBlob(url);
	}
}
