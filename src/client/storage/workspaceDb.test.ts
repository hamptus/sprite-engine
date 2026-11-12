import 'fake-indexeddb/auto';
import { describe, expect, it } from 'vitest';
import { WorkspaceDatabase } from './workspaceDb';

describe('WorkspaceDatabase (IndexedDB offline persistence)', () => {
  it('saves, lists, loads, and deletes sprite documents and workspace state', async () => {
    const db = new WorkspaceDatabase('spritestudio-test-db');
    const payload = new Uint8Array([83, 80, 83, 84, 1, 2, 3, 4]);

    await db.saveDocument({
      id: 'doc-1',
      name: 'Knight Walk',
      width: 32,
      height: 32,
      frameCount: 4,
      updatedAt: 1700000000000,
      thumbnailDataUrl: 'data:image/png;base64,AAAA',
      projectBytes: payload,
    });

    const loaded = await db.getDocument('doc-1');
    expect(loaded).not.toBeNull();
    expect(loaded?.name).toBe('Knight Walk');
    expect(Array.from(loaded?.projectBytes ?? [])).toEqual(Array.from(payload));

    const list = await db.listDocuments();
    expect(list).toHaveLength(1);
    expect(list[0].id).toBe('doc-1');

    await db.saveSessionPrefs({
      openDocIds: ['doc-1'],
      activeDocId: 'doc-1',
      primaryColor: '#FF5577FF',
      secondaryColor: '#112233FF',
      checkerboard: 'dark',
    });

    const prefs = await db.loadSessionPrefs();
    expect(prefs?.activeDocId).toBe('doc-1');
    expect(prefs?.primaryColor).toBe('#FF5577FF');

    await db.deleteDocument('doc-1');
    expect(await db.getDocument('doc-1')).toBeNull();
  });
});
