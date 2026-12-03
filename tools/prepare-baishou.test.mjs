import { test } from 'node:test';
import { strict as assert } from 'node:assert';
import { spawnSync } from 'node:child_process';

test('preparation rejects an unavailable backend before changing staging', () => {
  const result = spawnSync(process.execPath, ['tools/prepare-baishou.mjs', '--backend', 'Z:/missing-baishou'], { encoding: 'utf8' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /backend/i);
});
