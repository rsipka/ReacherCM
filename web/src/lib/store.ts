// Small key-value store in IndexedDB. It holds the sign-in (refresh token)
// and the vault identity as the device approval delivered it, without the
// identity key: only its copy sealed by the master password.

const DB = 'reachercm-web';
const STORE = 'kv';

function open(): Promise<IDBDatabase> {
	return new Promise((resolve, reject) => {
		const request = indexedDB.open(DB, 1);
		request.onupgradeneeded = () => request.result.createObjectStore(STORE);
		request.onsuccess = () => resolve(request.result);
		request.onerror = () => reject(request.error);
	});
}

async function run<T>(mode: IDBTransactionMode, use: (store: IDBObjectStore) => IDBRequest): Promise<T> {
	const db = await open();
	try {
		return await new Promise<T>((resolve, reject) => {
			// A request can succeed and still be rolled back. In particular,
			// a retry secret must commit before we send the refresh request.
			const transaction = db.transaction(STORE, mode);
			const request = use(transaction.objectStore(STORE));
			transaction.oncomplete = () => resolve(request.result as T);
			transaction.onabort = () => reject(transaction.error);
		});
	} finally {
		db.close();
	}
}

export function get<T>(key: string): Promise<T | undefined> {
	return run<T | undefined>('readonly', (store) => store.get(key));
}

export function put(key: string, value: unknown): Promise<void> {
	return run<void>('readwrite', (store) => store.put(value, key));
}

export function remove(key: string): Promise<void> {
	return run<void>('readwrite', (store) => store.delete(key));
}

export function clear(): Promise<void> {
	return run<void>('readwrite', (store) => store.clear());
}
