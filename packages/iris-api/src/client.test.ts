import { afterEach, describe, expect, it, vi } from 'vitest';
import { library, torrents } from './client';

type Call = { url: string; init?: RequestInit };

function script(...responses: Response[]) {
	const calls: Call[] = [];
	vi.stubGlobal(
		'fetch',
		vi.fn(async (url: string, init?: RequestInit) => {
			calls.push({ url, init });
			const next = responses.shift();
			if (!next) throw new Error(`unexpected call to ${url}`);
			return next;
		})
	);
	return calls;
}

const header = (c: Call) => (c.init?.headers as Record<string, string> | undefined)?.['X-Iris-Client'];

describe('every call goes through the client', () => {
	afterEach(() => vi.unstubAllGlobals());

	it('an expired access cookie refreshes once, then the call is made again', async () => {
		const json = { 'Content-Type': 'application/json' };
		const calls = script(
			new Response(null, { status: 401 }),
			new Response(JSON.stringify({ id: 'u1' }), { status: 200, headers: json }),
			new Response(JSON.stringify({ id: 'c1' }), { status: 200, headers: json })
		);
		await expect(library.collection('c1')).resolves.toMatchObject({ id: 'c1' });
		expect(calls.map((c) => c.url)).toEqual(['/api/library/collections/c1', '/api/auth/refresh', '/api/library/collections/c1']);
		expect(calls.every((c) => header(c)?.startsWith('web/'))).toBe(true);
	});

	it('a refusal is an error that carries its code', async () => {
		const body = JSON.stringify({ error: 'not_found', message: 'No such title.' });
		script(new Response(body, { status: 404, headers: { 'Content-Type': 'application/json' } }));
		await expect(library.collection('gone')).rejects.toMatchObject({ status: 404, code: 'not_found' });
	});

	it('a playback error report says who sends it and outlives the page', async () => {
		const calls = script(new Response(null, { status: 204 }));
		await torrents.reportPlaybackError('ih', 2, { tier: 'B', reason: 'decode', codec: 'hevc', browser: 'test' });
		expect(calls[0].url).toBe('/api/torrents/ih/files/2/playback-error');
		expect(calls[0].init).toMatchObject({ method: 'POST', keepalive: true });
		expect(header(calls[0])).toMatch(/^web\//);
	});

	it('a route parameter stays one path segment', async () => {
		const calls = script(new Response('{}', { status: 200, headers: { 'Content-Type': 'application/json' } }));
		await library.collection('x/../../admin/users');
		expect(calls[0].url).toBe('/api/library/collections/x%2F..%2F..%2Fadmin%2Fusers');
	});
});
