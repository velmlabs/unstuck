import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test } from 'vitest';

/**
 * The dialog plugin of the app puts its own `alert` and `confirm` in every page. Without its permission, which no page
 * has, they do nothing, and `confirm` gives a promise: always true in an `if`.
 */
const FORBIDDEN = [
  // Without a space, which the code never has there, but texts do.
  /(?<![\w$.])(?:alert|confirm)(?:\?\.)?\(/,
  /\b(?:window|globalThis|self|parent|top)\s*!?\s*\??\.\s*(?:alert|confirm)\b/,
  /\[\s*['"`](?:alert|confirm)['"`]\s*\]/,
];

function uses(text: string): boolean {
  return FORBIDDEN.some((pattern) => pattern.test(text));
}

test('knows a use when it sees one', () => {
  for (const text of [
    "alert('x')",
    "if (confirm('Delete?')) {",
    'window.confirm(text)',
    'window?.alert(text)',
    'const ask = globalThis.confirm;',
    "window['confirm'](text)",
  ]) {
    expect(uses(text), text).toBe(true);
  }
  for (const text of ['<div role="alert">', 'ref={confirm}', 'confirm.current?.focus()', 'onConfirm()', '// an alert (no link)', 'dialog.confirm()']) {
    expect(uses(text), text).toBe(false);
  }
});

test('no page of the app uses alert or confirm', () => {
  const root = join(import.meta.dirname, '..');
  // Parts of the viewer are in these pages.
  const files = ['src', '../../viewer/src'].flatMap((folder) =>
    readdirSync(join(root, folder), { recursive: true, encoding: 'utf8' })
      .filter((file) => /\.(?:tsx?|jsx?|html)$/.test(file) && !/\.test\./.test(file))
      .map((file) => join(root, folder, file)),
  );
  expect(files.length).toBeGreaterThan(20);
  const wrong = [join(root, 'index.html'), ...files].filter((file) => uses(readFileSync(file, 'utf8')));
  expect(wrong).toEqual([]);
});
