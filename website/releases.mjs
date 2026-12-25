const repository = 'https://github.com/kellertobias/TOSKCAD';
export const platforms = [
  { target: 'macos-arm64', name: 'macOS', detail: 'Apple silicon · macOS 13 or newer' },
  { target: 'windows-x64', name: 'Windows', detail: '64-bit Intel / AMD' },
  { target: 'linux-x64', name: 'Linux x64', detail: 'Intel / AMD · Ubuntu 24.04+ or Debian 13+' },
  { target: 'linux-arm64', name: 'Linux ARM64', detail: 'AArch64 · Ubuntu 24.04+, Debian 13+ or 64-bit Raspberry Pi OS (Trixie)' },
];
const versionPattern = /^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/;

function releaseUrl(url, path) {
  return typeof url === 'string' &&
    url.slice(0, repository.length).replace(/[A-Z]/g, letter => letter.toLowerCase()) === repository.toLowerCase() &&
    url.slice(repository.length) === path;
}

// Accept only GitHub-hosted assets belonging to this exact release.
export function releaseAsset(release, name) {
  const asset = release.assets?.find(asset => asset.name === name);
  if (!asset || !Number.isSafeInteger(asset.size) || asset.size <= 0) return null;
  const expected = `/releases/download/${encodeURIComponent(release.tag_name)}/${encodeURIComponent(name)}`;
  return releaseUrl(asset.browser_download_url, expected) ? asset : null;
}

export function publishedReleases(data) {
  if (!Array.isArray(data)) throw new Error('Unexpected GitHub response');
  return data.filter(release => !release.draft && versionPattern.test(release.tag_name) &&
    releaseUrl(release.html_url, `/releases/tag/${encodeURIComponent(release.tag_name)}`) &&
    Number.isFinite(Date.parse(release.published_at)) && Array.isArray(release.assets))
    .sort((a, b) => Date.parse(b.published_at) - Date.parse(a.published_at)).slice(0, 6);
}

export function downloadsFor(release) {
  const version = release.tag_name.match(versionPattern)?.[1];
  if (!version) return [];
  return platforms.map(platform => {
    // Never mix old updater-only assets with current desktop downloads.
    const current = release.assets.some(a => a.name?.startsWith(`toskcad-${version}-`));
    const stem = `${current ? 'toskcad' : 'multicad'}-${version}-${platform.target}`;
    const arch = { 'linux-x64': 'amd64', 'linux-arm64': 'arm64' }[platform.target];
    const packageName = `toskcad_${version}_${arch}.deb`;
    const deb = arch && releaseAsset(release, packageName);
    const debChecksum = deb && releaseAsset(release, packageName + '.sha256');
    const source = releaseAsset(release, `${stem}-sources.zip`);
    const executable = platform.target === 'windows-x64' && releaseAsset(release, `${stem}.exe`);
    const executableChecksum = executable && releaseAsset(release, `${stem}.exe.sha256`);
    return { ...platform, binary: releaseAsset(release, `${stem}.zip`),
      checksum: releaseAsset(release, `${stem}.zip.sha256`), source,
      debian: deb && debChecksum && source ? { file: deb, checksum: debChecksum } : null,
      portable: executable && executableChecksum && source ? { executable, checksum: executableChecksum } : null };
  });
}

function element(tag, text, className) {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (className) node.className = className;
  return node;
}
function link(text, href, className) {
  const node = element('a', text, className);
  node.href = href;
  return node;
}
function downloadSize(asset) {
  return (asset.size / 1024 / 1024).toLocaleString('en', { maximumFractionDigits: 1 });
}
export function formatPublishedAt(iso, timeZone) {
  return new Intl.DateTimeFormat('en-GB', {
    day: 'numeric', month: 'short', year: 'numeric',
    hour: '2-digit', minute: '2-digit', timeZoneName: 'shortOffset', timeZone,
  }).format(new Date(iso));
}

function publicationTime(release) {
  const date = element('time', formatPublishedAt(release.published_at));
  date.dateTime = release.published_at;
  return date;
}

function renderRelease(release) {
  const section = element('section', null, 'release-entry');
  const heading = element('div', null, 'release-heading');
  const title = element('h2', 'Latest release');
  title.id = 'latest-release-title';
  section.setAttribute('aria-labelledby', title.id);
  const date = publicationTime(release);
  heading.append(title, element('p', release.tag_name, 'release-version'), date, element('p', release.prerelease ? 'Pre-release development build' : 'Development build'), link('Release notes on GitHub ↗', release.html_url));
  section.append(heading, renderDownloads(release));
  return section;
}

function renderDownloads(release) {
  const downloads = element('div', null, 'download-list');
  for (const platform of downloadsFor(release)) {
    const row = element('div', null, 'download-row');
    const label = element('div');
    label.append(element('h3', platform.name), element('p', platform.detail));
    const files = element('div', null, 'download-files');
    const completeArchive = platform.binary && platform.checksum && platform.source;
    if (platform.portable) {
      const { executable, checksum } = platform.portable;
      label.append(element('p', 'Double-click the executable to start ToskCAD.'));
      files.append(link(`Download Windows .exe · ${downloadSize(executable)} MB`, executable.browser_download_url, 'action'));
      const supporting = element('div', null, 'download-support');
      supporting.append(link('EXE SHA-256', checksum.browser_download_url));
      if (completeArchive) {
        supporting.append(link('Windows ZIP', platform.binary.browser_download_url), link('ZIP SHA-256', platform.checksum.browser_download_url));
      }
      supporting.append(link('Windows sources', platform.source.browser_download_url));
      files.append(supporting);
    } else if (platform.debian) {
      const { file, checksum } = platform.debian;
      files.append(link(`Download .deb · ${downloadSize(file)} MB`, file.browser_download_url, 'action'));
      const supporting = element('div', null, 'download-support');
      supporting.append(link('DEB SHA-256', checksum.browser_download_url));
      if (completeArchive) {
        supporting.append(link('Linux ZIP', platform.binary.browser_download_url), link('ZIP SHA-256', platform.checksum.browser_download_url));
      }
      supporting.append(link('Linux sources', platform.source.browser_download_url));
      files.append(supporting);
    } else if (completeArchive) {
      files.append(link(`Download ${platform.name} · ${downloadSize(platform.binary)} MB`, platform.binary.browser_download_url, 'action'));
      const supporting = element('div', null, 'download-support');
      supporting.append(link(`${platform.name} SHA-256`, platform.checksum.browser_download_url), link(`${platform.name} sources`, platform.source.browser_download_url));
      files.append(supporting);
    } else {
      files.append(element('p', 'A complete download is not available for this platform in this release.'));
    }
    row.append(label, files);
    downloads.append(row);
  }
  return downloads;
}

export async function loadReleases() {
  const status = document.querySelector('#release-status');
  const title = document.querySelector('#status-title');
  const copy = document.querySelector('#status-copy');
  const retry = document.querySelector('#retry-releases');
  const latest = document.querySelector('#latest-release');
  const archive = document.querySelector('#release-archive');
  const earlier = document.querySelector('#earlier-releases');
  retry.hidden = true;
  status.hidden = false;
  title.textContent = 'Finding the latest release…';
  copy.textContent = 'Checking GitHub for published downloads.';
  latest.setAttribute('aria-busy', 'true');
  earlier.setAttribute('aria-busy', 'true');
  try {
    const response = await fetch('https://api.github.com/repos/kellertobias/TOSKCAD/releases?per_page=20', {
      headers: { Accept: 'application/vnd.github+json' }, signal: AbortSignal.timeout(15000),
    });
    if (!response.ok) throw new Error(`GitHub returned ${response.status}`);
    const releases = publishedReleases(await response.json());
    const [current, ...older] = releases;
    latest.replaceChildren(...(current ? [renderRelease(current)] : []));
    earlier.replaceChildren(...older.map(release => {
      const row = element('details', null, 'archive-row');
      const summary = element('summary', null, 'archive-summary');
      const date = publicationTime(release);
      summary.append(element('strong', release.tag_name), date);
      const content = element('div', null, 'archive-downloads');
      content.append(renderDownloads(release), link('Release notes on GitHub ↗', release.html_url));
      row.append(summary, content);
      return row;
    }));
    archive.hidden = older.length === 0;
    if (releases.length) status.hidden = true;
    else {
      title.textContent = 'No downloads published yet.';
      copy.textContent = 'The first release will appear here after its platform builds pass. You can follow progress on GitHub or build from source.';
    }
  } catch {
    title.textContent = 'Couldn’t load the release list.';
    copy.textContent = 'GitHub may be temporarily unavailable or limiting requests. Try again, or use the GitHub Releases link above to download directly.';
    retry.hidden = false;
  } finally {
    latest.setAttribute('aria-busy', 'false');
    earlier.setAttribute('aria-busy', 'false');
  }
}
if (typeof document !== 'undefined') {
  document.querySelector('#retry-releases').addEventListener('click', loadReleases);
  loadReleases();
}
