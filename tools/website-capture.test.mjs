import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import test from 'node:test';

const read = path => readFileSync(new URL('../' + path, import.meta.url));
const sha = bytes => createHash('sha256').update(bytes).digest('hex');

function checkRelease(record) {
  const repo = 'https://github.com/kellertobias/toskcad';
  assert.match(record.version, /^ToskCAD \d+\.\d+\.\d+$/);
  assert.match(record.commit, /^[a-f0-9]{40}$/);
  assert.equal(record.release, repo + '/releases/tag/v' + record.version.split(' ')[1]);
  assert.match(record.run, /^https:\/\/github\.com\/kellertobias\/toskcad\/actions\/runs\/\d+$/);
  for (const key of ['binary', 'archive']) assert.match(record[key], /^[a-f0-9]{64}$/);
}

test('homepage and manual screenshots and film retain their release provenance', () => {
  const {homepage, manual, film: record} = JSON.parse(read('tools/website-capture.json'));
  checkRelease(homepage);
  checkRelease(manual);
  checkRelease(record);
  assert.equal(homepage.website, sha(read('tools/website-screenshots.json')));
  assert.equal(manual.manual, sha(read('tools/manual-screenshots.json')));
  const home = read('website/index.html').toString();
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

test('cabinet captures demonstrate shelf adjustment in Front and the live preview', () => {
  const {homepage, manual} = JSON.parse(read('tools/website-capture.json'));
  for (const [section, record, id, support] of [
    ['website', homepage, 'cabinet-assistant', 'Fixed'],
    ['manual', manual, 'wood-cabinet', 'Fixed'],
    ['manual', manual, 'cabinet', 'System 32'],
  ]) {
    const {expected} = JSON.parse(read('tools/' + section + '-recipes.json')).find(row => row.id === id);
    checkRelease(record.overrides?.[id] ?? record);
    assert.ok(expected.includes('@preview') && expected.includes('Individual shelves'), id);
    assert.ok(expected.some(label => label.includes('Drag a shelf in Front')), id);
    assert.ok(expected.some(label => label.startsWith('Shelf 1 · ' + support) && label.includes('underside')), id);
  }
});

test('the hero keeps its editable project and Render uses one camera preview', () => {
  const home = read('website/index.html').toString();
  const {homepage} = JSON.parse(read('tools/website-capture.json'));
  assert.match(home, /class="hero-shot native-capture" href="assets\/logo-construction\.webp/);
  assert.deepEqual(read('website/assets/toskcad-logo.tcd'), read('assets/branding/toskcad-logo.tcd'));
  const hash = sha(read('website/assets/toskcad-logo.tcd'));
  assert.equal(homepage.downloads['toskcad-logo.tcd'], hash);
  assert.ok(home.includes('href="assets/toskcad-logo.tcd?v=' + hash.slice(0,12) + '" download'));
  assert.doesNotMatch(home, /finished-render|Light the drill guide|drill-guide-studio\.tcd|drill-guide-render\.png/);
  assert.equal(home.match(/href="assets\/view-render\.webp/g)?.length, 1);
  const capture = homepage.overrides['view-render'];
  assert.match(capture.commit, /^[a-f0-9]{40}$/);
  assert.match(capture.binary, /^[a-f0-9]{64}$/);
  for (const [, target] of home.matchAll(/href="#([^"]+)"/g)) {
    assert.ok(home.includes('id="' + target + '"'), 'missing target ' + target);
  }
});
