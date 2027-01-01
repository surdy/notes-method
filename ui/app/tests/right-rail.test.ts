import test from 'node:test';
import assert from 'node:assert/strict';

import type { NoteSummary } from '$lib/api';
import {
	buildBacklinksQuery,
	buildOutgoingLinksQuery,
	buildRailMetadata,
	escapeSqlLiteral,
	isDashboardNote,
	unknownBacklinks,
	unknownOutgoing
} from '../src/lib/right-rail.ts';

const note: NoteSummary = {
	path: "Customers/O'Brien/Account Info.md",
	title: 'Account Info',
	tags: ['account']
};

test('escapeSqlLiteral doubles single quotes for SQL string literals', () => {
	assert.equal(escapeSqlLiteral("Customers/O'Brien/Account Info.md"), "Customers/O''Brien/Account Info.md");
});

test('right rail queries escape note paths before interpolating them', () => {
	const back = buildBacklinksQuery("Customers/O'Brien/Bob's Plan.md");
	assert.equal(back.split("'Customers/O''Brien/Bob''s Plan.md'").length, 3);
	assert.equal(back.includes("O'B"), false);

	const outgoing = buildOutgoingLinksQuery(note.path);
	assert.equal(outgoing.split("'Customers/O''Brien/Account Info.md'").length, 3);
	assert.equal(outgoing.includes("O'B"), false);
});

test('buildRailMetadata shows all public fields generically', () => {
	assert.deepEqual(
		buildRailMetadata({ ...note, tags: ['alpha', 'beta'] }, {
			type: 'dashboard',
			date: '2026-05-11',
			tags: ['alpha', 42, 'beta']
		}),
		{
			type: 'dashboard',
			date: '2026-05-11',
			tags: ['alpha', 'beta']
		}
	);
});

test('isDashboardNote checks frontmatter type', () => {
	assert.equal(isDashboardNote({ type: 'dashboard' }), true);
	assert.equal(isDashboardNote({ type: 'meeting' }), false);
	assert.equal(isDashboardNote(null), false);
});

test('links that nobody knows are told', () => {
	assert.equal(unknownOutgoing(null), null);
	assert.equal(unknownOutgoing({ links_unknown: null }), null);
	assert.match(unknownOutgoing({ links_unknown: 'it is long' }) ?? '', /unknown, because it is long\.$/);
	assert.equal(unknownBacklinks(null), null);
	// An older daemon.
	assert.equal(unknownBacklinks({}), null);
	assert.equal(unknownBacklinks({ unknown_notes: 0 }), null);
	assert.match(unknownBacklinks({ unknown_notes: 1 }) ?? '', /^1 note could/);
	assert.match(unknownBacklinks({ unknown_notes: 2 }) ?? '', /^2 notes could/);
});
