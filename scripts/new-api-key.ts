// Prints a new API token and the SHA-256 hash to store in the API_KEYS secret.
//
//   npx tsx scripts/new-api-key.ts [key_id]
//   node scripts/new-api-key.ts [key_id]      (Node 22.18 or later runs TypeScript directly)
//
// Give the token to the caller and keep only the hash in API_KEYS. The token is shown once.

import { createHash, randomBytes } from 'node:crypto';

const keyId = process.argv[2] ?? 'my_key';
if (!/^[A-Za-z0-9_-]{1,64}$/.test(keyId)) {
  console.error('The key id may use only A-Z, a-z, 0-9, _ and - (at most 64 characters).');
  process.exit(1);
}

const token = `sk_${randomBytes(32).toString('base64url')}`;
const hash = createHash('sha256').update(token).digest('hex');

console.log(`key id: ${keyId}`);
console.log(`token:  ${token}`);
console.log(`sha256: ${hash}`);
console.log('');
console.log('API_KEYS entry (merge into the JSON object):');
console.log(JSON.stringify({ [keyId]: hash }));
