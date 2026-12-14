import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

test('已弃用的硅基流动播报不得重新出现在设置、预览默认值和随包指南', () => {
  const src = fileURLToPath(new URL('../src/', import.meta.url));
  const files = readdirSync(src, { recursive: true, encoding: 'utf8' })
    .filter(file => /\.tsx?$/.test(file))
    .map(file => join(src, file));
  files.push(fileURLToPath(new URL('../../../docs/drafts/新手必看-1分钟上手.txt', import.meta.url)));
  for (const file of files) {
    const retired = /cosyvoice[-_ ]?2\b|聊天语音同\s*Key/i.exec(readFileSync(file, 'utf8'));
    assert.equal(retired?.[0], undefined, file);
  }
});
