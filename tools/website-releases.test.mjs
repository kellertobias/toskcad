import assert from 'node:assert/strict';
import test from 'node:test';
import { downloadsFor, formatPublishedAt, publishedReleases } from '../website/releases.mjs';
const base = 'https://github.com/kellertobias/TOSKCAD';
function fixture(tag = 'v1.2.3') {
  const names = ['macos-arm64', 'windows-x64', 'linux-x64', 'linux-arm64'].flatMap(target => {
    const stem = `multicad-${tag.slice(1)}-${target}`;
    return [`${stem}.zip`, `${stem}.zip.sha256`, `${stem}-sources.zip`];
  });
  return { tag_name: tag, html_url: `${base}/releases/tag/${tag}`, published_at: '2026-10-31T12:00:00Z',
    assets: names.map(name => ({ name, size: 1048576, browser_download_url: `${base}/releases/download/${tag}/${name}` })) };
}
test('ToskCAD downloads take precedence over upgrade aliases and require matching DEB checksums', () => {
  const release = fixture();
  const add = name => release.assets.push({ name, size: 1024, browser_download_url: `${base}/releases/download/v1.2.3/${name}` });
  for (const { name } of [...release.assets]) add(name.replace('multicad-', 'toskcad-'));
  for (const arch of ['amd64', 'arm64']) {
    add(`toskcad_1.2.3_${arch}.deb`);
    add(`toskcad_1.2.3_${arch}.deb.sha256`);
  }
  const rows = downloadsFor(release);
  assert(rows.every(row => row.binary.name.startsWith('toskcad-')));
  assert.equal(rows[2].debian.file.name, 'toskcad_1.2.3_amd64.deb');
  assert.equal(rows[3].debian.file.name, 'toskcad_1.2.3_arm64.deb');
  release.assets.pop();
  assert.equal(downloadsFor(release)[3].debian, null);
  release.assets = release.assets.filter(a => a.name !== 'toskcad-1.2.3-linux-x64-sources.zip');
  assert.equal(downloadsFor(release)[2].debian, null);
});
test('release page selects exact runtime, source and checksum assets for every platform', () => {
  const downloads = downloadsFor(fixture());
  assert.equal(downloads.length, 4);
  assert.equal(downloads.find(entry => entry.target === 'linux-arm64').name, 'Linux ARM64');
  for (const entry of downloads) {
    assert(entry.binary.name.endsWith(`${entry.target}.zip`));
    assert(entry.checksum.name.endsWith(`${entry.target}.zip.sha256`));
    assert(entry.source.name.endsWith(`${entry.target}-sources.zip`));
    assert.equal(entry.portable, null);
  }
});
test('Windows portable executable requires its own checksum and matching sources', () => {
  const release = fixture();
  const stem = 'multicad-1.2.3-windows-x64.exe';
  const add = name => release.assets.push({ name, size: 1024,
    browser_download_url: `${base}/releases/download/${release.tag_name}/${name}` });
  add(stem);
  assert.equal(downloadsFor(release)[1].portable, null);
  add(`${stem}.sha256`);
  const rows = downloadsFor(release);
  assert.equal(rows[1].portable.executable.name, stem);
  assert.equal(rows[1].portable.checksum.name, `${stem}.sha256`);
  assert.equal(rows[0].portable, null);
  assert.equal(rows[2].portable, null);
  release.assets.at(-1).browser_download_url = `${base}/releases/download/v1.2.2/${stem}.sha256`;
  assert.equal(downloadsFor(release)[1].portable, null);
  release.assets.at(-1).browser_download_url = `${base}/releases/download/${release.tag_name}/${stem}.sha256`;
  release.assets = release.assets.filter(asset => !asset.name.endsWith('windows-x64-sources.zip'));
  assert.equal(downloadsFor(release)[1].portable, null);
});
test('incomplete, empty or foreign download assets cannot become download links', () => {
  const release = fixture();
  release.assets[0].browser_download_url = 'https://other.example/app.zip';
  release.assets[3].size = 0;
  release.assets.splice(6, 3);
  const downloads = downloadsFor(release);
  assert.equal(downloads[0].binary, null);
  assert.equal(downloads[1].binary, null);
  assert.equal(downloads[2].binary, null);
  assert.equal(downloads[3].binary.name, 'multicad-1.2.3-linux-arm64.zip');
  assert.deepEqual(downloadsFor({ tag_name: '../bad' }), []);
});
test('publication time includes the local day, minute and UTC offset across a date boundary', () => {
  const instant = '2026-07-14T22:37:51Z';
  assert.match(formatPublishedAt(instant, 'Europe/Berlin'), /15 Jul 2026.*00:37 GMT\+2$/);
  assert.match(formatPublishedAt(instant, 'America/New_York'), /14 Jul 2026.*18:37 GMT-4$/);
  assert.equal(formatPublishedAt(instant), formatPublishedAt(instant, Intl.DateTimeFormat().resolvedOptions().timeZone));
});

test('only published releases from this repository are shown, newest first', () => {
  const current = fixture();
  const old = { ...fixture('v1.2.2'), published_at: '2026-10-01T12:00:00Z' };
  assert.deepEqual(publishedReleases([old, { ...current, draft: true }, current,
    { ...current, html_url: 'javascript:alert(1)' }, { ...current, published_at: 'bad' }]), [current, old]);
  assert.deepEqual(publishedReleases([]), []);
  assert.throws(() => publishedReleases({ message: 'rate limited' }));
});
test('GitHub repository casing can vary while tag and asset paths stay exact', () => {
  const release = fixture();
  const canonical = 'https://github.com/kellertobias/toskcad';
  release.html_url = release.html_url.replace(base, canonical);
  for (const asset of release.assets) asset.browser_download_url = asset.browser_download_url.replace(base, canonical);
  const executable = 'multicad-1.2.3-windows-x64.exe';
  for (const name of [executable, `${executable}.sha256`]) {
    release.assets.push({ name, size: 1024, browser_download_url: `${canonical}/releases/download/v1.2.3/${name}` });
  }
  assert.deepEqual(publishedReleases([release]), [release]);
  const downloads = downloadsFor(release);
  assert(downloads.every(entry => entry.binary && entry.checksum && entry.source));
  assert.equal(downloads[1].portable.executable.name, executable);
  release.assets.at(-1).browser_download_url += '?unexpected';
  assert.equal(downloadsFor(release)[1].portable, null);
  release.html_url = release.html_url.replace(canonical, `${canonical}-different`);
  assert.deepEqual(publishedReleases([release]), []);
  release.html_url = `${canonical}/releases/tag/v1.2.3`.replace('kellertobias', 'Kellertobias');
  assert.deepEqual(publishedReleases([release]), []);
});
