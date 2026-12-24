/** Access ViewModel (permissions-sharing spec): who has access to one document or
 * folder and from where, the roles given on it, and the links of a document. */

import { untrack } from 'svelte';

import { ROLE_LABELS } from '$lib/access';
import { ApiError } from '$lib/api/http';
import { accessErrorMessage } from '$lib/api/orgUsers';
import {
	createShareLink,
	grantAccess,
	listAccess,
	listGrants,
	listShareLinks,
	removeGrant,
	revokeShareLink,
	type AccessGrant,
	type AccessSource,
	type PersonAccess,
	type ShareLink,
	type SharePermission,
	type ShareRole,
	type ShareTarget
} from '$lib/api/sharing';

export interface Person {
	user_id: string;
	/** The strongest access they have. */
	role: ShareRole;
	/** The role given on this very item, if any. */
	granted: ShareRole | null;
	/** What else gives them access. */
	elsewhere: AccessSource[];
}

const UNNAMED: Record<AccessSource['kind'], string> = {
	workspace: 'its workspace',
	teamspace: 'its teamspace',
	folder: 'a folder above it',
	document: 'the document',
	private_owner: 'a folder above it',
	link: 'a share link'
};

/** For example: Write from the folder “Plans”. */
export function describeSource(source: AccessSource, target: ShareTarget): string {
	const owns = source.kind === 'private_owner';
	if (owns && source.id === target.id) return `Owns this ${target.kind}`;
	const kind = owns ? 'folder' : source.kind;
	const place = source.name ? `the ${kind} “${source.name}”` : UNNAMED[source.kind];
	return owns ? `Owns ${place}` : `${ROLE_LABELS[source.role]} from ${place}`;
}

function toPerson(access: PersonAccess, target: ShareTarget): Person {
	const isDirect = (s: AccessSource) => s.kind === target.kind && s.id === target.id;
	return {
		user_id: access.user_id,
		role: access.role,
		granted: access.sources.find(isDirect)?.role ?? null,
		elsewhere: access.sources.filter((source) => !isDirect(source))
	};
}

const fromGrant = ({ user_id, role }: AccessGrant): Person => ({
	user_id,
	role,
	granted: role,
	elsewhere: []
});

export function createAccess(target: ShareTarget & { name: string }) {
	let people = $state<Person[]>([]);
	let complete = $state(true);
	let links = $state<ShareLink[]>([]);
	let error = $state<string | null>(null);
	let invited = $state<string | null>(null);
	let busy = $state(false);
	// null until the first answer: who has access is for owners only.
	let canManage = $state<boolean | null>(null);

	async function guard<T>(action: () => Promise<T>): Promise<T | null> {
		error = null;
		try {
			return await action();
		} catch (err) {
			error = accessErrorMessage(err);
			return null;
		}
	}

	/** An owner from another organization, with a grant from earlier, may only see
	 * the roles that were given on the document. */
	async function readPeople(): Promise<void> {
		try {
			const access = await listAccess(target);
			people = access.map((person) => toPerson(person, target));
			complete = true;
		} catch (err) {
			if (!(err instanceof ApiError && err.status === 404)) throw err;
			people = (await listGrants(target)).map(fromGrant);
			complete = false;
		}
	}

	async function readLinks(): Promise<void> {
		if (target.kind === 'document') links = await listShareLinks(target.id);
	}

	/** Leaves `error` alone on success, so a failed change stays visible. */
	async function refresh(): Promise<void> {
		try {
			await Promise.all([readPeople(), readLinks()]);
			canManage = true;
		} catch (err) {
			if (err instanceof ApiError && err.status === 403) {
				canManage = false;
				people = [];
				links = [];
				return;
			}
			error = (err as Error).message;
		}
	}

	/** Refreshes after a failure too: the list may be what was out of date. */
	async function change(action: () => Promise<unknown>): Promise<boolean> {
		invited = null;
		busy = true;
		const done = await guard(async () => {
			await action();
			return true;
		});
		await refresh();
		busy = false;
		return done === true;
	}

	return {
		target,
		/** The people who were given a role on the item itself. */
		get given(): Person[] {
			return people.filter((person) => person.granted !== null);
		},
		/** Those who only have access from elsewhere. */
		get inherited(): Person[] {
			return people.filter((person) => person.granted === null);
		},
		/** Whether access from elsewhere is known. */
		get complete() {
			return complete;
		},
		get busy() {
			return busy;
		},
		/** Whether the caller owns the item; null while unknown. */
		get canManage() {
			return canManage;
		},
		get links() {
			return links;
		},
		get error() {
			return error;
		},
		get invited() {
			return invited;
		},

		/** Views load from effects, and a request reads the access token. Tracked, each
		 * token refresh would load again and discard what the user is doing. */
		async load() {
			error = null;
			invited = null;
			await untrack(refresh);
		},

		async grant(userId: string, role: ShareRole): Promise<boolean> {
			const ok = await change(() => grantAccess(target, userId, role));
			if (ok) invited = userId;
			return ok;
		},

		async setRole(userId: string, role: ShareRole): Promise<boolean> {
			return change(() => grantAccess(target, userId, role));
		},

		async remove(userId: string): Promise<boolean> {
			return change(() => removeGrant(target, userId));
		},

		async createLink(permission: SharePermission) {
			await guard(async () => {
				const link = await createShareLink(target.id, permission);
				links = [...links, link];
			});
		},

		async revokeLink(linkId: string) {
			await guard(async () => {
				const revoked = await revokeShareLink(target.id, linkId);
				links = links.map((l) => (l.id === linkId ? revoked : l));
				await readPeople(); // some may have had access through it
			});
		},

		linkUrl(link: ShareLink): string {
			return `${location.origin}/share/${link.id}`;
		}
	};
}

export type AccessVM = ReturnType<typeof createAccess>;
