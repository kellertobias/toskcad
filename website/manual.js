const browser = document.querySelector('.manual-browser');
const search = document.querySelector('.manual-search');
const query = document.querySelector('#manual-query');
const status = document.querySelector('#manual-count');
const list = document.querySelector('#manual-features');
const detail = document.querySelector('#manual-detail');
const sources = document.querySelector('#manual-source');
const sections = [...sources.querySelectorAll('.manual-section')];
const sectionLinks = [...list.querySelectorAll('[data-feature]')];
const entries = new Map([...sources.querySelectorAll('.manual-entry')].map(entry => [entry.id, entry]));
const groups = new Map(sections.map(section => [section.id, [...section.querySelectorAll('.manual-entry')]]));
let selected;

function currentTarget() {
  const hash = location.hash.slice(1);
  return entries.get(hash) || groups.get(hash)?.[0] || entries.get('feature-box');
}

function show(entry, focus = false) {
  selected = entry.id;
  for (const link of sectionLinks) {
    if (link.dataset.feature === selected) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
  }
  const panel = entry.cloneNode(true);
  panel.removeAttribute('id');
  const title = panel.querySelector('h3');
  const heading = document.createElement('h2');
  heading.id = 'manual-feature-title';
  heading.tabIndex = -1;
  heading.textContent = title.textContent;
  const icon = sectionLinks.find(link => link.dataset.feature === selected).querySelector('img').cloneNode();
  heading.prepend(icon);
  title.replaceWith(heading);
  detail.replaceChildren(panel);
  const active = sectionLinks.find(link => link.dataset.feature === selected);
  const bounds = list.getBoundingClientRect();
  const linkBounds = active.getBoundingClientRect();
  if (linkBounds.top < bounds.top || linkBounds.bottom > bounds.bottom) {
    list.scrollTop += linkBounds.top - bounds.top - 20;
  }
  if (focus) heading.focus({ preventScroll: true });
}

function filter() {
  const words = query.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
  const matches = [];
  for (const link of sectionLinks) {
    const entry = entries.get(link.dataset.feature);
    const haystack = (entry.textContent + ' ' + entry.dataset.aliases).toLowerCase();
    link.parentElement.hidden = !words.every(word => haystack.includes(word));
    if (!link.parentElement.hidden) matches.push(entry);
  }
  for (const group of list.querySelectorAll('.manual-feature-group')) {
    group.hidden = !group.querySelector('li:not([hidden])');
  }
  status.textContent = matches.length === 1 ? '1 feature' : `${matches.length} features`;
  return matches;
}

list.addEventListener('click', event => {
  const link = event.target.closest('[data-feature]');
  if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  if (location.hash !== link.hash) history.pushState(null, '', link.hash);
  show(entries.get(link.dataset.feature), true);
  detail.scrollIntoView({ block: 'start' });
});

query.addEventListener('input', () => {
  const matches = filter();
  if (!matches.length) {
    selected = null;
    detail.replaceChildren();
    return;
  }
  if (!matches.some(entry => entry.id === selected)) show(matches[0]);
});

window.addEventListener('hashchange', () => {
  const hash = location.hash.slice(1);
  if (hash && !entries.has(hash) && !groups.has(hash)) return;
  query.value = '';
  filter();
  show(currentTarget());
  detail.scrollIntoView({ block: 'start' });
});

filter();
show(currentTarget());
sources.hidden = true;
browser.classList.add('is-enhanced');
search.hidden = false;
if (location.hash && entries.has(location.hash.slice(1))) detail.scrollIntoView({ block: 'start' });
