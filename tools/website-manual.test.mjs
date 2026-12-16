import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync, readdirSync} from 'node:fs';
import test from 'node:test';

const read = path => readFileSync(new URL('../' + path, import.meta.url));
const sha = bytes => createHash('sha256').update(bytes).digest('hex');
const manifest = read('tools/manual-recipes.json');
const rows = JSON.parse(manifest);
const index = JSON.parse(read('tools/manual-screenshots.json'));
const html = read('website/manual.html').toString();
const articles = [...html.matchAll(/<article class="manual-entry" id="feature-([a-z0-9-]+)"[\s\S]*?<\/article>/g)];
const names = articles.map(([,id]) => id);

function validateImage(article, id, bytes) {
  const hash = sha(bytes);
  assert.equal(hash, index.images[id], id + ' has a changed or substituted image');
  const path = 'assets/manual/' + id + '.webp?v=' + hash.slice(0,12);
  assert.equal(article.match(/<figure>/g)?.length, 1, id + ' needs one figure');
  assert.equal(article.match(/<img /g)?.length, 1, id + ' needs one screenshot');
  assert.ok(article.includes('<figure><a href="' + path + '"><img src="' + path + '"'),
    id + ' must link to its own screenshot');
  assert.match(article, /loading="lazy" decoding="async" alt="[^"]+"/);
  // Pillow's opaque, lossy 2x WebPs use a VP8 key frame.
  assert.equal(bytes.toString('ascii', 8, 16), 'WEBPVP8 ');
  assert.equal(bytes.readUInt16LE(26) & 0x3fff, 2720);
  assert.equal(bytes.readUInt16LE(28) & 0x3fff, 1720);
}

test('each manual feature has a distinct replay and visible evidence', () => {
  assert.ok(names.length > 0);
  assert.equal(new Set(names).size, names.length);
  assert.deepEqual(rows.map(row => row.id), names);
  assert.equal(index.recipes, sha(manifest), 'regenerate after changing recipes');
  const commands = new Set();
  for (const {id, fixture, mode, steps, expected, bounds} of rows) {
    assert.ok(steps.length && expected.some(s => s.length && !s.startsWith('@')), id);
    assert.ok(steps.some(s => /^(invoke|click|press|import|hover):/.test(s)), id);
    const command = JSON.stringify([fixture, mode, steps]);
    assert.ok(!commands.has(command), id + ' duplicates another tool state');
    commands.add(command);
    if (['Model','Simulation'].includes(mode)) {
      assert.equal(bounds?.length, 2, id);
      assert.ok(bounds.every(point => point.length === 3 && point.every(Number.isFinite)), id);
      assert.ok(bounds[1].some((v,i) => v > bounds[0][i]), id);
    }
    if (steps.includes('preview:')) assert.ok(expected.includes('@preview'), id);
  }
});

test('every feature has a distinct menu entry with an available icon', () => {
  const links = [...html.matchAll(/href="#feature-([a-z0-9-]+)" data-feature="feature-\1"><img src="assets\/manual-icons\/([a-z0-9-]+)\.svg"/g)];
  assert.deepEqual(links.map(([, id]) => id).sort(), [...names].sort());
  for (const [, id, icon] of links) {
    assert.match(read('website/assets/manual-icons/' + icon + '.svg').toString(), /<svg\b/, id);
  }
});

test('each manual entry links to its own complete native WebP', () => {
  assert.deepEqual(Object.keys(index.images), names);
  assert.equal(new Set(Object.values(index.images)).size, names.length, 'duplicate screenshot');
  const dir = new URL('../website/assets/manual/', import.meta.url);
  assert.deepEqual(readdirSync(dir).sort(), names.map(id => id + '.webp').sort());
  for (const [article,id] of articles) validateImage(article, id, read('website/assets/manual/' + id + '.webp'));
});

test('reject a removed figure, generic fallback or swapped image', () => {
  const [article,id] = articles[0];
  const bytes = read('website/assets/manual/' + id + '.webp');
  assert.throws(() => validateImage(article.replace('<figure>', ''), id, bytes), /one figure/);
  assert.throws(() => validateImage(article.replace('assets/manual/', 'assets/'), id, bytes), /own screenshot/);
  assert.throws(() => validateImage(article, id, read('website/assets/manual/' + names[1] + '.webp')), /substituted/);
});

test('each manual topic has a command example and safe field documentation', () => {
  for (const [article,id] of articles) {
    assert.equal(article.match(/class="command-example"/g)?.length, 1, id);
    assert.match(article, /class="command-example">.*?<code>[^<]+<\/code>/, id);
    assert.match(article, /class="command-note">[^<\s]/, id);
    assert.doesNotMatch(article, /pending verification|run this token/i, id);
    const fields = article.match(/<details class="command-fields">.*?<\/details>/g) ?? [];
    assert.ok(fields.length <= 1, id);
    for (const field of fields) {
      assert.match(field, /<code>(set |choose |controls )/, id);
      assert.doesNotMatch(field, /\/Users\/|\/private\/|[a-f0-9]{8}-[a-f0-9]{4}-/i, id);
    }
  }
});

test('command examples use current field names and look up occurrence IDs at runtime', () => {
  const fields = id => articles.find(([,name]) => name === id)[0]
    .match(/<details class="command-fields">.*?<\/details>/)?.[0] ?? '';
  assert.match(fields('panel'), /set Length = 800</);
  assert.match(fields('panel'), /set Width = 400</);
  assert.doesNotMatch(fields('panel'), /Length \(u\)|Width \(v\)/);
  for (const id of ['sphere', 'cylinder']) assert.match(fields(id), /set Radius = 20</);
  assert.match(fields('parameter'), /set Search parameters =/);
  assert.match(fields('library'), /set Search Library =/);
  assert.match(fields('symbol'), /controls Box 1<.*choose #ID =/);
  assert.match(fields('symbol'), /controls None<.*choose #ID =/);
  assert.doesNotMatch(fields('symbol'), /choose (None|Box 1) =/);
  for (const id of names) assert.doesNotMatch(fields(id), / · [a-f0-9]{6}\b/i, id);
});
