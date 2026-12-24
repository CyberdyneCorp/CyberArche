/** Moving documents and folders between folders, teamspaces and the private space
 * (document-model spec). The place decides who has access, so a move that changes
 * this is confirmed first. */

import { strongest } from '$lib/access';
import { getDocument } from '$lib/api/documents';
import {
	getFolder,
	moveFolder,
	moveToPrivate,
	moveToTeamspace,
	placeInFolder,
	type Folder
} from '$lib/api/folders';
import { ApiError } from '$lib/api/http';
import { listAccess, type ShareTarget } from '$lib/api/sharing';
import type { Teamspace } from '$lib/api/teamspaces';
import { dialogs } from './dialogs.svelte';
import { toasts } from './toasts.svelte';

export type MovedItem = ShareTarget;

/** Neither a folder nor a teamspace: the private space of the person who moves. */
export interface Destination {
	folder?: Folder;
	teamspace?: Teamspace;
}

/** Names of the places the person can see. */
export interface PlaceNames {
	folderName(id: string): string | undefined;
	teamspaceName(id: string): string | undefined;
}

interface Place {
	teamspaceId: string | null;
	folderId: string | null;
	/** Whose private item it is; null in a teamspace. */
	ownerId: string | null;
	/** Null for a private space, and for a place that cannot be named. */
	name: string | null;
}

type Placed = { teamspace_id: string | null; owner_id?: string | null };

function placeOf(item: Placed, folderId: string | null, names: PlaceNames): Place {
	const teamspaceId = item.teamspace_id;
	const name = folderId
		? names.folderName(folderId)
		: teamspaceId && names.teamspaceName(teamspaceId);
	return { teamspaceId, folderId, ownerId: item.owner_id ?? null, name: name || null };
}

function destinationPlace({ folder, teamspace }: Destination, userId: string | null): Place {
	return {
		teamspaceId: folder?.teamspace_id ?? teamspace?.id ?? null,
		folderId: folder?.id ?? null,
		ownerId: folder ? (folder.owner_id ?? null) : teamspace ? null : userId,
		name: folder?.name ?? teamspace?.name ?? null
	};
}

const sameScope = (a: Place, b: Place) =>
	a.teamspaceId === b.teamspaceId && a.ownerId === b.ownerId;

/** The people a folder, or one above it, is shared with, each with their role. */
async function sharedWith(folderId: string | null): Promise<string> {
	if (!folderId) return '';
	const people = (await listAccess({ kind: 'folder', id: folderId })).map(({ user_id, sources }) => {
		const roles = sources.filter((s) => s.kind === 'folder').map((s) => s.role);
		return roles.length ? `${user_id} ${strongest(roles)}` : '';
	});
	return people.filter(Boolean).sort().join('\n');
}

/** Whether the move can change who has access. Only owners may see the shares of a
 * folder, so for anyone else it counts as a change. */
async function changesAccess(from: Place, to: Place): Promise<boolean> {
	if (!sameScope(from, to)) return true;
	try {
		const [before, after] = await Promise.all([
			sharedWith(from.folderId),
			sharedWith(to.folderId)
		]);
		return before !== after;
	} catch {
		return true;
	}
}

function describe(place: Place): string | null {
	if (!place.folderId && !place.teamspaceId) return null; // a private space
	const kind = place.folderId ? 'folder' : 'teamspace';
	return place.name ? `“${place.name}”` : `the ${kind} it is in`;
}

function consequences(from: Place, to: Place, userId: string | null): string {
	const [left, entered] = [describe(from), describe(to)];
	const lines = [];
	if (left) lines.push(`People who have access only through ${left} will lose it.`);
	if (entered) lines.push(`People with access to ${entered} will get it.`);
	if (from.ownerId && from.ownerId !== userId && from.ownerId !== to.ownerId) {
		lines.push('Its present owner will lose it, unless they have access in another way.');
	}
	if (to.ownerId && to.ownerId !== from.ownerId) {
		const owner = to.ownerId === userId ? 'you' : `the owner of ${entered}`;
		lines.push(`It will belong to ${owner}.`);
	}
	lines.push('Access that someone was given on it directly stays.');
	return lines.join(' ');
}

async function find(item: MovedItem, names: PlaceNames) {
	if (item.kind === 'document') {
		const document = await getDocument(item.id);
		const from = placeOf(document, document.folder_id ?? null, names);
		return { from, title: document.title || 'Untitled' };
	}
	const folder = await getFolder(item.id);
	return { from: placeOf(folder, folder.parent_folder_id, names), title: folder.name };
}

function send({ kind, id }: MovedItem, { folder, teamspace }: Destination): Promise<unknown> {
	if (kind === 'folder') {
		return moveFolder(id, { parent_folder_id: folder?.id, teamspace_id: teamspace?.id });
	}
	if (folder) return placeInFolder(id, folder.id);
	return teamspace ? moveToTeamspace(id, teamspace.id) : moveToPrivate(id);
}

function failure(error: unknown): string {
	if (!(error instanceof ApiError)) return (error as Error).message;
	return error.status === 409 ? 'it was changed meanwhile, try again' : error.detail;
}

/** Moves an item after asking where needed. False when there was nothing to do or
 * the person decided against it; a failure is shown to them. */
export async function moveItem(
	item: MovedItem,
	destination: Destination,
	names: PlaceNames,
	userId: string | null
): Promise<boolean> {
	if (item.kind === 'folder' && item.id === destination.folder?.id) return false;
	let title = 'it';
	try {
		const found = await find(item, names);
		title = `“${found.title}”`;
		const { from } = found;
		const to = destinationPlace(destination, userId);
		if (sameScope(from, to) && from.folderId === to.folderId) return false;
		if (await changesAccess(from, to)) {
			const agreed = await dialogs.confirm({
				title: `Move ${title}?`,
				message: consequences(from, to, userId),
				confirmLabel: 'Move'
			});
			if (!agreed) return false;
		}
		await send(item, destination);
	} catch (error) {
		toasts.error(`Couldn't move ${title}: ${failure(error)}`);
	}
	return true;
}
