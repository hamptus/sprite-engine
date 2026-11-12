export interface StoredDocumentRecord {
  id: string;
  name: string;
  width: number;
  height: number;
  frameCount: number;
  updatedAt: number;
  thumbnailDataUrl: string;
  projectBytes: Uint8Array;
}

export interface StoredDocumentSummary {
  id: string;
  name: string;
  width: number;
  height: number;
  frameCount: number;
  updatedAt: number;
  thumbnailDataUrl: string;
}

export interface SessionPreferences {
  openDocIds: string[];
  activeDocId: string;
  primaryColor: string;
  secondaryColor: string;
  checkerboard: 'dark' | 'light';
}

const DB_VERSION = 1;
const STORE_DOCUMENTS = 'documents';
const STORE_SESSION = 'session';
const SESSION_KEY = 'workspace-prefs';

interface RawStoredDocument {
  id: string;
  name: string;
  width: number;
  height: number;
  frameCount: number;
  updatedAt: number;
  thumbnailDataUrl: string;
  projectBytes: Uint8Array | ArrayBuffer | number[];
}

function normalizeBytes(input: unknown): Uint8Array {
  if (input instanceof Uint8Array) {
    return new Uint8Array(input);
  }
  if (ArrayBuffer.isView(input)) {
    return new Uint8Array(input.buffer.slice(input.byteOffset, input.byteOffset + input.byteLength));
  }
  if (
    input instanceof ArrayBuffer ||
    Object.prototype.toString.call(input) === '[object ArrayBuffer]'
  ) {
    return new Uint8Array(input as ArrayBuffer);
  }
  if (Array.isArray(input)) {
    return new Uint8Array(input);
  }
  return new Uint8Array(0);
}

function validateDocId(id: string): string {
  const trimmed = id.trim();
  if (!trimmed || trimmed.length > 128) {
    throw new Error(`Invalid document id '${id}'`);
  }
  return trimmed;
}

export class WorkspaceDatabase {
  private readonly dbName: string;
  private dbPromise: Promise<IDBDatabase> | null = null;

  constructor(dbName = 'spritestudio-workspace-v1') {
    if (!dbName || !dbName.trim()) {
      throw new Error('Database name must be non-empty');
    }
    this.dbName = dbName.trim();
  }

  private open(): Promise<IDBDatabase> {
    if (this.dbPromise) {
      return this.dbPromise;
    }
    if (typeof indexedDB === 'undefined') {
      return Promise.reject(new Error('IndexedDB is unavailable in this environment'));
    }

    this.dbPromise = new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open(this.dbName, DB_VERSION);

      request.onupgradeneeded = () => {
        const db = request.result;
        if (!db.objectStoreNames.contains(STORE_DOCUMENTS)) {
          const store = db.createObjectStore(STORE_DOCUMENTS, { keyPath: 'id' });
          store.createIndex('updatedAt', 'updatedAt', { unique: false });
        }
        if (!db.objectStoreNames.contains(STORE_SESSION)) {
          db.createObjectStore(STORE_SESSION);
        }
      };

      request.onsuccess = () => {
        const db = request.result;
        db.onversionchange = () => {
          db.close();
          this.dbPromise = null;
        };
        resolve(db);
      };

      request.onerror = () => {
        this.dbPromise = null;
        reject(
          new Error(
            `Failed to open IndexedDB '${this.dbName}': ${request.error?.message ?? 'unknown error'}`
          )
        );
      };
    });

    return this.dbPromise;
  }

  async saveDocument(record: StoredDocumentRecord): Promise<void> {
    const id = validateDocId(record.id);
    if (!record.projectBytes || record.projectBytes.byteLength === 0) {
      throw new Error(`Cannot save empty project bytes for document '${id}'`);
    }
    const db = await this.open();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_DOCUMENTS, 'readwrite');
      const store = tx.objectStore(STORE_DOCUMENTS);
      const cleanRecord: StoredDocumentRecord = {
        id,
        name: record.name.trim() || 'Untitled',
        width: Math.max(1, Math.floor(record.width)),
        height: Math.max(1, Math.floor(record.height)),
        frameCount: Math.max(1, Math.floor(record.frameCount)),
        updatedAt: Number.isFinite(record.updatedAt) ? record.updatedAt : Date.now(),
        thumbnailDataUrl: record.thumbnailDataUrl || '',
        projectBytes: new Uint8Array(record.projectBytes),
      };
      store.put(cleanRecord);
      tx.oncomplete = () => resolve();
      tx.onerror = () =>
        reject(new Error(`Failed saving document '${id}': ${tx.error?.message ?? 'tx error'}`));
      tx.onabort = () =>
        reject(new Error(`Aborted saving document '${id}': ${tx.error?.message ?? 'tx aborted'}`));
    });
  }

  async getDocument(id: string): Promise<StoredDocumentRecord | null> {
    const cleanId = validateDocId(id);
    const db = await this.open();
    return new Promise<StoredDocumentRecord | null>((resolve, reject) => {
      const tx = db.transaction(STORE_DOCUMENTS, 'readonly');
      const store = tx.objectStore(STORE_DOCUMENTS);
      const req = store.get(cleanId);
      req.onsuccess = () => {
        const raw = req.result as RawStoredDocument | undefined;
        if (!raw) {
          resolve(null);
          return;
        }
        resolve({
          id: raw.id,
          name: raw.name,
          width: raw.width,
          height: raw.height,
          frameCount: raw.frameCount,
          updatedAt: raw.updatedAt,
          thumbnailDataUrl: raw.thumbnailDataUrl,
          projectBytes: normalizeBytes(raw.projectBytes),
        });
      };
      req.onerror = () =>
        reject(new Error(`Failed reading document '${cleanId}': ${req.error?.message ?? 'error'}`));
    });
  }

  async listDocuments(): Promise<StoredDocumentSummary[]> {
    const db = await this.open();
    return new Promise<StoredDocumentSummary[]>((resolve, reject) => {
      const tx = db.transaction(STORE_DOCUMENTS, 'readonly');
      const store = tx.objectStore(STORE_DOCUMENTS);
      const req = store.getAll();
      req.onsuccess = () => {
        const rows = (req.result as RawStoredDocument[]) ?? [];
        const summaries: StoredDocumentSummary[] = rows
          .map((row) => ({
            id: row.id,
            name: row.name,
            width: row.width,
            height: row.height,
            frameCount: row.frameCount,
            updatedAt: row.updatedAt,
            thumbnailDataUrl: row.thumbnailDataUrl,
          }))
          .sort((a, b) => b.updatedAt - a.updatedAt);
        resolve(summaries);
      };
      req.onerror = () =>
        reject(new Error(`Failed listing documents: ${req.error?.message ?? 'error'}`));
    });
  }

  async deleteDocument(id: string): Promise<void> {
    const cleanId = validateDocId(id);
    const db = await this.open();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_DOCUMENTS, 'readwrite');
      tx.objectStore(STORE_DOCUMENTS).delete(cleanId);
      tx.oncomplete = () => resolve();
      tx.onerror = () =>
        reject(new Error(`Failed deleting document '${cleanId}': ${tx.error?.message ?? 'error'}`));
    });
  }

  async saveSessionPrefs(prefs: SessionPreferences): Promise<void> {
    const db = await this.open();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_SESSION, 'readwrite');
      tx.objectStore(STORE_SESSION).put(prefs, SESSION_KEY);
      tx.oncomplete = () => resolve();
      tx.onerror = () =>
        reject(new Error(`Failed saving session prefs: ${tx.error?.message ?? 'error'}`));
    });
  }

  async loadSessionPrefs(): Promise<SessionPreferences | null> {
    const db = await this.open();
    return new Promise<SessionPreferences | null>((resolve, reject) => {
      const tx = db.transaction(STORE_SESSION, 'readonly');
      const req = tx.objectStore(STORE_SESSION).get(SESSION_KEY);
      req.onsuccess = () => {
        resolve((req.result as SessionPreferences | undefined) ?? null);
      };
      req.onerror = () =>
        reject(new Error(`Failed loading session prefs: ${req.error?.message ?? 'error'}`));
    });
  }

  async close(): Promise<void> {
    if (!this.dbPromise) {
      return;
    }
    const db = await this.dbPromise;
    db.close();
    this.dbPromise = null;
  }
}
