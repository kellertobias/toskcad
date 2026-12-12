const search = document.querySelector('.manual-search');
const query = document.querySelector('#manual-query');
const status = document.querySelector('#manual-count');
const sections = [...document.querySelectorAll('.manual-section')];
const entries = sections.flatMap(section => [...section.querySelectorAll('.manual-entry')]);

function filter() {
  const words = query.value.toLowerCase().trim().split(/\s+/).filter(Boolean);
  let count = 0;
  for (const entry of entries) {
    const haystack = (entry.textContent + ' ' + entry.dataset.aliases).toLowerCase();
    entry.hidden = !words.every(word => haystack.includes(word));
    if (!entry.hidden) count++;
  }
  for (const section of sections) {
    section.hidden = !section.querySelector('.manual-entry:not([hidden])');
  }
  status.textContent = count === 1 ? '1 feature' : count + ' features';
}

query.addEventListener('input', filter);
window.addEventListener('hashchange', () => {
  const target = document.getElementById(location.hash.slice(1));
  if (target && (target.hidden || target.closest('[hidden]'))) {
    query.value = '';
    filter();
    target.scrollIntoView();
  }
});
filter();
search.hidden = false;
