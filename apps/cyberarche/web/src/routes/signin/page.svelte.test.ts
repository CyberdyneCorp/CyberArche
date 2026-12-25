import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import Page from './+page.svelte';

const state = vi.hoisted(() => ({ goto: vi.fn(), login: vi.fn(), url: '' }));
vi.mock('$app/navigation', () => ({ goto: state.goto }));
vi.mock('$app/state', () => ({
	page: {
		get url() {
			return new URL(state.url, 'http://localhost');
		}
	}
}));
vi.mock('$lib/viewmodels/session.svelte', () => ({
	session: { login: state.login, busy: false, error: null }
}));

describe('sign-in page', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;

	beforeEach(() => {
		target = document.createElement('div');
		document.body.append(target);
		state.goto.mockReset();
	});
	afterEach(() => {
		unmount(instance);
		target.remove();
	});

	async function signIn(url: string, accepted = true) {
		state.url = url;
		state.login.mockResolvedValue(accepted);
		instance = mount(Page, { target });
		flushSync();
		const submit = new Event('submit', { bubbles: true, cancelable: true });
		target.querySelector('form')!.dispatchEvent(submit);
		await new Promise((resolve) => setTimeout(resolve));
	}

	it.each([
		['/signin?next=%2Fshare%2Flink-1', '/share/link-1'],
		['/signin?next=https%3A%2F%2Fevil.example', '/'],
		['/signin', '/']
	])('goes from %s to %s', async (url, next) => {
		await signIn(url);
		expect(state.goto).toHaveBeenCalledExactlyOnceWith(next);
	});

	it('stays when signing in is refused', async () => {
		await signIn('/signin?next=%2Fshare%2Flink-1', false);
		expect(state.goto).not.toHaveBeenCalled();
	});
});
