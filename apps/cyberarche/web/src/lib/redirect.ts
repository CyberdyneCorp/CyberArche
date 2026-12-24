/** Where to go after signing in. Only a path of this app is accepted, since the
 * address comes from the query string and anyone can write that. */
export function nextPath(url: URL): string {
	const next = url.searchParams.get('next');
	if (!next) return '/';
	try {
		const target = new URL(next, url.origin);
		return target.origin === url.origin ? target.pathname + target.search : '/';
	} catch {
		return '/';
	}
}

export const signInPath = (next: string) => `/signin?next=${encodeURIComponent(next)}`;
