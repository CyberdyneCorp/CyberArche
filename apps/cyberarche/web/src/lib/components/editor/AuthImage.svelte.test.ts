import { flushSync, mount, unmount } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { loadFile } from '$lib/api/files';
import AuthImage from './AuthImage.svelte';

vi.mock('$lib/api/files', () => ({ loadFile: vi.fn() }));

describe('AuthImage', () => {
	let target: HTMLElement;
	let instance: Record<string, unknown>;

	beforeEach(() => {
		vi.useFakeTimers();
		vi.mocked(loadFile).mockReset();
		URL.createObjectURL = () => 'blob:shown';
		URL.revokeObjectURL = () => {};
		target = document.createElement('div');
	});
	afterEach(() => {
		unmount(instance);
		vi.useRealTimers();
	});

	async function open(wait: number) {
		instance = mount(AuthImage, { target, props: { src: '/file', documentId: 'doc-1' } });
		flushSync();
		await vi.advanceTimersByTimeAsync(wait);
		flushSync();
	}

	it('tries again while the block of a new image is not stored yet', async () => {
		vi.mocked(loadFile).mockRejectedValueOnce(new Error('404')).mockResolvedValue(new Blob());
		await open(1000);
		expect(loadFile).toHaveBeenCalledTimes(2);
		expect(loadFile).toHaveBeenCalledWith('doc-1', '/file');
		expect(target.querySelector('img')!.getAttribute('src')).toBe('blob:shown');
	});

	it('gives up in the end', async () => {
		vi.mocked(loadFile).mockRejectedValue(new Error('404'));
		await open(60_000);
		expect(loadFile).toHaveBeenCalledTimes(3);
		expect(target.textContent).toContain("Couldn't load image");
	});
});
