import test from 'node:test';
import assert from 'node:assert/strict';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { MarkdownPreview, MAX_PREVIEW_CHARACTERS, previewUrl } from '../src/MarkdownPreview.ts';

const render = content => renderToStaticMarkup(createElement(MarkdownPreview, { content }));

test('preview renders headings emphasis lists quotes code and GFM tables', () => {
  const html = render('# Heading\n\n**bold** *italic* ~~old~~\n\n- one\n- two\n\n1. first\n\n> quote\n\n`inline`\n\n```rust\nlet n = 1;\n```\n\n| A | B |\n|---|---|\n| x | y |');
  for (const tag of ['h1', 'strong', 'em', 'del', 'ul', 'ol', 'blockquote', 'pre', 'code', 'table']) {
    assert.ok(html.includes(`<${tag}`), tag);
  }
});
test('RustyNotes underline syntax renders without enabling raw HTML', () => {
  const html = render('Before ++underlined words++ after `++code++`\n\n<u>raw</u>');
  assert.ok(html.includes('<u>underlined words</u>'));
  assert.ok(html.includes('<code>++code++</code>'));
  assert.doesNotMatch(html, /<u>raw<\/u>/);
  assert.doesNotMatch(html, /rustynotes-underline|href=/);
});
test('preview task checkboxes are read-only', () => {
  const html = render('- [x] done\n- [ ] todo');
  assert.equal((html.match(/disabled=""/g) || []).length, 2);
  assert.equal((html.match(/checked=""/g) || []).length, 1);
});
test('links and HTTPS images require an explicit click', () => {
  const html = render('[site](https://example.com) ![remote](https://example.com/tracker.png) ![local](file:///etc/passwd) ![data](data:image/png;base64,AAAA)\n\nhttps://example.com');
  assert.ok(html.includes('Load image: remote'));
  assert.ok(html.includes('local — not loaded'));
  assert.equal(previewUrl('https://user@example.com'), null);
  assert.equal(previewUrl('http://example.com/image', true), null);
  assert.equal(previewUrl('javascript:alert(1)'), null);
  assert.doesNotMatch(html, /<(a|img|link|iframe|video|audio)\b|\s(?:href|src|srcset)=/i);
});
test('raw HTML scripts and handlers cannot become executable DOM', () => {
  const html = render('<script>alert(1)</script>\n\n<img src="https://example.com" onerror="alert(2)">\n\n<iframe src="https://example.com"></iframe>\n\n[sneaky](javascript:alert%281%29)\n\n<style>body{display:none}</style>');
  assert.doesNotMatch(html, /<(script|img|iframe|style)\b|onerror=|href=/i);
});
test('plain text stays text and original Markdown is unchanged', () => {
  const content = '日本語 🌍 **bold**\r\n\n`<script>example</script>`';
  const before = content;
  assert.ok(render(content).includes('&lt;script&gt;'));
  assert.equal(content, before);
});
test('empty and oversized notes have safe non-destructive fallbacks', () => {
  assert.ok(render('  ').includes('This note is empty'));
  assert.ok(render('x'.repeat(MAX_PREVIEW_CHARACTERS + 1)).includes('too large to preview'));
});

test('underline spans bold italic links and code without changing code contents', () => {
  assert.equal(render('++**bold**++'), '<p><u><strong>bold</strong></u></p>');
  assert.equal(render('++hello *world*++'), '<p><u>hello <em>world</em></u></p>');
  assert.ok(render('++[label](https://example.com)++').includes('<u><span'));
  assert.equal(render('++`code`++'), '<p><u><code>code</code></u></p>');
  assert.equal(render('`++code++`'), '<p><code>++code++</code></p>');
  assert.equal(render('++one++ and ++**two**++'), '<p><u>one</u> and <u><strong>two</strong></u></p>');
});

test('unmatched and multiline underline markers remain literal', () => {
  assert.equal(render('++unfinished'), '<p>++unfinished</p>');
  assert.equal(render('++one\ntwo++'), '<p>++one\ntwo++</p>');
  assert.ok(render('```\n++code++\n```').includes('<code>++code++\n</code>'));
});
