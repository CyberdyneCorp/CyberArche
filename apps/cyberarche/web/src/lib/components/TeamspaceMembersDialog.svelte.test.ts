import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { toasts } from '$lib/viewmodels/toasts.svelte';
import TeamspaceMembersDialog from './TeamspaceMembersDialog.svelte';

const ADA = { id: 'u-ada', email: 'ada@acme.dev', avatar_url: null, is_active: true };

describe('TeamspaceMembersDialog', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;
	let posted: unknown[];

	beforeEach(() => {
		target = document.createElement('div');
		document.body.appendChild(target);
		posted = [];
	});
	afterEach(() => {
		unmount(instance);
		target.remove();
		for (const toast of toasts.items) toasts.dismiss(toast.id);
		vi.unstubAllGlobals();
	});

	async function open({ directory = 200, invite = 201 } = {}) {
		const reply = (status: number, body: unknown) => ({
			ok: status < 400,
			status,
			json: async () => (status < 400 ? body : { detail: 'refused' })
		});
		vi.stubGlobal(
			'fetch',
			vi.fn(async (url: string, init?: RequestInit) => {
				if (url.includes('/org/users')) return reply(directory, { users: [ADA], total: 1 });
				if (init?.method === 'POST') {
					posted.push(JSON.parse(String(init.body)));
					return reply(invite, {});
				}
				return reply(200, [{ user_id: 'u-ada', role: 'viewer', granted_at: '' }]);
			})
		);
		const props = { teamspaceId: 'ts-1', teamspaceName: 'Team', onclose: vi.fn() };
		instance = mount(TeamspaceMembersDialog, { target, props });
		await settle();
	}
	async function settle() {
		await new Promise((resolve) => setTimeout(resolve));
		flushSync();
	}
	const find = <T extends HTMLElement>(testid: string) =>
		target.querySelector<T>(`[data-testid="${testid}"]`);
	async function inviteAda() {
		find('ts-invite-user')!.dispatchEvent(new Event('focus'));
		flushSync();
		find('ts-invite-user-option')!.click();
		flushSync();
		find('ts-invite')!.click();
		await settle();
	}

	it('invites a person picked from the directory, and lists people by email', async () => {
		await open();
		expect(find('ts-member')!.textContent).toContain('ada@acme.dev');
		expect(find<HTMLButtonElement>('ts-invite')!.disabled).toBe(true);

		await inviteAda();

		expect(posted).toEqual([{ user_id: 'u-ada', role: 'editor' }]);
		expect(find<HTMLInputElement>('ts-invite-user')!.value).toBe('');
	});

	it('cannot invite without the directory, and still lists the members', async () => {
		await open({ directory: 503 });
		expect(find('ts-invite-user-problem')!.textContent).toContain('cannot be reached');
		expect(find<HTMLButtonElement>('ts-invite')!.disabled).toBe(true);
		expect(find('ts-member')!.textContent).toContain('u-ada');
	});

	it.each([
		[403, 'Only owners can invite people'],
		[422, '422: refused'],
		[503, 'The directory cannot be reached. Try again later.']
	])('says why an invitation failed (%i)', async (invite, message) => {
		await open({ invite });
		await inviteAda();
		expect(toasts.items.at(-1)!.message).toBe(message);
	});
});
