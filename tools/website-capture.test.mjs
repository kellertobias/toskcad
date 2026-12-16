import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import test from 'node:test';

const read = path => readFileSync(new URL('../' + path, import.meta.url));
const sha = bytes => createHash('sha256').update(bytes).digest('hex');

test('the published screenshots and film match one release capture record', () => {
  const record = JSON.parse(read('tools/website-capture.json'));
  const home = read('website/index.html').toString();
  const repo = 'https://github.com/kellertobias/toskcad';
  assert.match(record.version, /^ToskCAD \d+\.\d+\.\d+$/);
  assert.match(record.commit, /^[a-f0-9]{40}$/);
  assert.equal(record.release, repo + '/releases/tag/v' + record.version.split(' ')[1]);
  assert.match(record.run, /^https:\/\/github\.com\/kellertobias\/toskcad\/actions\/runs\/\d+$/);
  for (const key of ['binary', 'archive']) assert.match(record[key], /^[a-f0-9]{64}$/);
  for (const page of ['website', 'manual']) {
    assert.equal(record[page], sha(read('tools/' + page + '-screenshots.json')), page);
  }
  for (const suffix of ['.mp4', '-poster.webp', '.en.vtt']) {
    const path = 'media/workshop-build' + suffix;
    const hash = sha(read('website/' + path));
    assert.equal(record.media[path], hash, path);
    const links = [...home.matchAll(/(?:poster|src|href)="(media\/workshop-build[^"]+)"/g)]
      .map(([,url]) => url).filter(url => url.split('?')[0] === path);
    assert.equal(links.length, suffix === '.mp4' ? 2 : 1, path);
    for (const link of links) assert.equal(link, path + '?v=' + hash.slice(0,12));
  }
});

test('homepage screenshots and cache keys match the capture index', () => {
  const {recipes, images} = JSON.parse(read('tools/website-screenshots.json'));
  assert.equal(sha(read('tools/website-recipes.json')), recipes);
  const links = [...read('website/index.html').toString().matchAll(/assets\/([a-z0-9-]+)\.webp(?:\?v=([\w.-]+))?/g)];
  assert.deepEqual(new Set(links.map(([,name]) => name)), new Set(Object.keys(images)));
  for (const [name, hash] of Object.entries(images)) {
    assert.equal(sha(read('website/assets/' + name + '.webp')), hash, name);
  }
  for (const [,name,key] of links) assert.equal(key, images[name].slice(0,12), name);
});
