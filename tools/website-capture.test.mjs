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

test('hero and finished render link to the original editable projects', () => {
  const home = read('website/index.html').toString();
  const {homepage} = JSON.parse(read('tools/website-capture.json'));
  assert.match(home, /class="hero-shot native-capture" href="assets\/logo-construction\.webp/);
  assert.deepEqual(read('website/assets/toskcad-logo.tcd'), read('assets/branding/toskcad-logo.tcd'));
  const png = read('website/assets/drill-guide-render.png');
  assert.equal(png.toString('hex', 0, 8), '89504e470d0a1a0a');
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [1920,1080]);
  for (const file of ['toskcad-logo.tcd','drill-guide-studio.tcd','drill-guide-render.png']) {
    const hash = sha(read('website/assets/' + file));
    assert.equal(homepage.downloads[file], hash);
    assert.ok(home.includes('href="assets/' + file + '?v=' + hash.slice(0,12) + '" download'));
  }
  assert.ok(home.includes('src="assets/drill-guide-render.png?v=' + sha(png).slice(0,12) + '"'));
  for (const name of ['prepare-render','export-render']) {
    assert.equal(homepage.timelines[name], sha(read('tools/fixtures/website-screenshots/' + name + '.json')));
  }
});
