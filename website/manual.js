const browser = document.querySelector('.manual-browser');
const categories = document.querySelector('.manual-categories');
const search = document.querySelector('.manual-search');
const query = document.querySelector('#manual-query');
const status = document.querySelector('#manual-count');
const list = document.querySelector('#manual-features');
const detail = document.querySelector('#manual-detail');
const sources = document.querySelector('#manual-source');
const categoryLinks = [...categories.querySelectorAll('a')];
const groups = [...list.querySelectorAll('.manual-feature-group')];
const entries = new Map([...sources.querySelectorAll('.manual-entry')].map(entry => [entry.id, entry]));
const toolLinks = new Map([...list.querySelectorAll('[data-feature]')].map(link => [link.dataset.feature, link]));
let category;
let selected;

function show(entry, focus = false) {
  toolLinks.get(selected)?.removeAttribute('aria-current');
  selected = entry?.id;
  detail.replaceChildren();
  if (!entry) {
    const message = document.createElement('p');
    message.textContent = 'No tools match this search in the selected category.';
    detail.append(message);
    return;
  }
  const link = toolLinks.get(selected);
  link.setAttribute('aria-current', 'location');
  const panel = entry.cloneNode(true);
  panel.removeAttribute('id');
  const title = panel.querySelector('h3');
  const heading = document.createElement('h2');
  heading.id = 'manual-feature-title';
  heading.tabIndex = -1;
  heading.textContent = title.textContent;
  heading.prepend(link.querySelector('img').cloneNode());
  title.replaceWith(heading);
  detail.append(panel);
  const bounds = list.getBoundingClientRect();
  const linkBounds = link.getBoundingClientRect();
  if (linkBounds.top < bounds.top || linkBounds.bottom > bounds.bottom) {
    list.scrollTop += linkBounds.top - bounds.top - 20;
  }
  if (focus) heading.focus({ preventScroll: true });
}

function filter(preferred) {
  const words = query.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
  const group = groups.find(group => group.dataset.category === category);
  const matches = [];
  for (const link of group.querySelectorAll('[data-feature]')) {
    const entry = entries.get(link.dataset.feature);
    const haystack = (entry.textContent + ' ' + entry.dataset.aliases).toLowerCase();
    link.parentElement.hidden = !words.every(word => haystack.includes(word));
    if (!link.parentElement.hidden) matches.push(entry);
  }
  status.textContent = matches.length === 1 ? '1 tool' : `${matches.length} tools`;
  show(matches.find(entry => entry.id === preferred) || matches[0]);
}

function selectCategory(id, preferred) {
  category = id;
  for (const group of groups) group.hidden = group.dataset.category !== category;
  for (const link of categoryLinks) {
    if (link.hash === `#${category}`) link.setAttribute('aria-current', 'location');
    else link.removeAttribute('aria-current');
  }
  query.value = '';
  list.scrollTop = 0;
  filter(preferred);
}

function showLocation() {
  const hash = location.hash.slice(1);
  const entry = entries.get(hash);
  const target = entry?.closest('.manual-section').id || hash;
  selectCategory(groups.some(group => group.dataset.category === target) ? target : 'project', entry?.id);
}

function followClick(event, selector, action) {
  const link = event.target.closest(selector);
  if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
  event.preventDefault();
  if (location.hash !== link.hash) history.pushState(null, '', link.hash);
  action(link);
}

categories.addEventListener('click', event => {
  followClick(event, 'a', link => selectCategory(link.hash.slice(1)));
});
list.addEventListener('click', event => {
  followClick(event, '[data-feature]', link => {
    show(entries.get(link.dataset.feature), true);
    detail.scrollIntoView({ block: 'start' });
  });
});
query.addEventListener('input', () => filter(selected));
window.addEventListener('hashchange', showLocation);

sources.hidden = true;
browser.classList.add('is-enhanced');
categories.hidden = false;
search.hidden = false;
showLocation();
