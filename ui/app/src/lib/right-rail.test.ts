import { describe, expect, it } from 'vitest';

import type { NoteSummary } from './api';
import { buildRailMetadata } from './right-rail.ts';

const baseNote: NoteSummary = {
	path: 'General/Prototype Notes.md',
	title: 'Prototype Notes',
	tags: ['research'],
	frontmatter: null
};

describe('buildRailMetadata', () => {
	it('shows all public frontmatter keys and tags as generic metadata', () => {
		expect(
			buildRailMetadata({ ...baseNote, tags: ['research', 'prototype'] }, {
				date: '2025-01-16',
				tags: ['research', 'prototype'],
				stage: 'discovery',
				score: 3,
				_icon: '🔬',
				_internal: 'hidden',
				empty: ''
			})
		).toEqual({
			date: '2025-01-16',
			tags: ['research', 'prototype'],
			stage: 'discovery',
			score: 3
		});
	});

	it('returns null when only private frontmatter keys are present', () => {
		expect(
			buildRailMetadata(
				{ ...baseNote, tags: [] },
				{ _icon: '🔬', _system: 'internal' }
			)
		).toBeNull();
	});

	it('shows the tags that the daemon found, whatever stands in the properties', () => {
		for (const [tags, frontmatter] of [
			[['work'], { Tags: ['#work'] }],
			[['work'], { tags: ['work', 'project x', '2024'] }],
			[['work'], { tags: 'work' }]
		] as const) {
			expect(buildRailMetadata({ ...baseNote, tags: [...tags] }, frontmatter)).toEqual({ tags });
		}
		expect(buildRailMetadata({ ...baseNote, tags: [] }, { tags: ['2024'] })).toBeNull();
		// The list of notes is not there yet.
		expect(buildRailMetadata(null, { tags: ['work'] })).toEqual({ tags: ['work'] });
	});

	it('uses tags from note when frontmatter has none', () => {
		expect(
			buildRailMetadata(
				{ ...baseNote, tags: ['work', 'urgent'] },
				{ title: 'Something' }
			)
		).toEqual({
			title: 'Something',
			tags: ['work', 'urgent']
		});
	});
});
