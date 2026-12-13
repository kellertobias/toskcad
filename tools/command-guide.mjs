// Feed this the output of project_shell_review --command-audit. Keep the
// hand-written examples, image URLs and other article text intact.
import {readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {isDeepStrictEqual} from 'node:util';

const directory = process.argv[2];
if (!directory) throw Error('Supply the native command audit directory');
const read = file => readFileSync(file, 'utf8');
const manual = new URL('../website/manual.html', import.meta.url);
let html = read(manual).replace(/<details class="command-fields">.*?<\/details>\n/gs, '');
const recipes = JSON.parse(read(new URL('manual-recipes.json', import.meta.url)));
const escape = s => s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');
const general = new Set(['Project Name', 'Project Description', 'Selection · Auto']);
const sheet = new Set(['Paper size', 'Orientation', 'Printable margin', 'Paper length', 'Model length',
  'Projection', 'Page number', 'Title', 'Author', 'Project', 'Revision', 'Checker']);
for (const {id, fixture, steps, expected} of recipes) {
  const snapshot = JSON.parse(read(join(directory, id + '.json')));
  if (snapshot.id !== id || snapshot.fixture !== fixture || !isDeepStrictEqual(steps, snapshot.steps)
      || !isDeepStrictEqual(expected, snapshot.expected)) throw Error('Stale audit for ' + id);
  const fields = [];
  for (const [label, type, value] of snapshot.controls) {
    if (type === 'action' || label === 'Unlabelled input' || (general.has(label) && id !== 'project-metadata')) continue;
    if (snapshot.mode === 'Drawings' && id !== 'page-setup' && sheet.has(label) && !(label==='Orientation' && id.startsWith('drawing-') && !['Portrait','Landscape'].includes(value))) continue;
    if (id !== 'export-set' && id.startsWith('export-')) continue;
    if ((label+value).match(/(\/Users\/|\/private\/|[A-Za-z]:\\|[0-9a-f]{8}-[0-9a-f]{4}-|\n)/i) || value.length > 95) continue;
    const kind = type === 'choice' ? 'choose' : 'set';
    const name = kind + ' ' + label;
    const format = type === 'choice' ? 'choice' : type === 'number' || /^-?\d+(\.\d+)?$/.test(value) ? 'number' : 'text';
    fields.push({name, format, value});
  }
  if (!fields.length) continue;
  // The two Domino members are enumerated by generated entity ID. Keep
  // their menu examples in name order without rearranging the other fields.
  if (id === 'domino') {
    const choices = fields.filter(f => f.format === 'choice').sort((a, b) => a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
    let next = 0;
    for (const [i, field] of fields.entries()) {
      if (field.format === 'choice') fields[i] = choices[next++];
    }
  }
  const rows = fields.map(({name, format, value}) => {
    // A selected occurrence can supply both the menu name and its value.
    // Its short ID belongs to this run only. Show how to find the live menu.
    const occurrence = format === 'choice' && value.match(/^(.+) · [0-9a-f]{6}$/i);
    if (occurrence && name === 'choose ' + value) {
      return '<li>Run <code>controls ' + escape(occurrence[1]) + '</code> and find the choice. '
        + 'In <code>choose #ID = …</code>, use its current #ID and the full option name, including its suffix.</li>';
    }
    const repeated = fields.filter(f => f.name === name).length > 1;
    if (repeated && format === 'choice') {
      return '<li>Run <code>controls ' + escape(name.slice('choose '.length)) + '</code>. '
        + 'Use the #ID of the intended choice row in <code>choose #ID = …</code>.</li>';
    }
    if (format==='choice' && name==='choose '+value) {
      return '<li>Selected <code>'+escape(value)+'</code> · <code>choose '+escape(value)+' = …</code></li>';
    }
    const example = repeated ? 'controls ' + name.slice(name.indexOf(' ')+1) : name + ' = ' + (value || '…');
    return '<li><code>'+escape(example)+'</code> · '+format+(repeated ? ', use a printed #ID' : '')+'</li>';
  });
  const a = html.indexOf('id="feature-'+id+'"');
  const end = html.indexOf('</article>',a);
  if (a < 0 || end < 0) throw Error('Missing manual entry ' + id);
  const detail = '<details class="command-fields"><summary>Fields in this example</summary>'
    + '<p>Values reflect the example project. Use <code>controls</code> for your current defaults. Replace … with a value.</p>'
    + '<ul>'+[...new Set(rows)].join('')+'</ul></details>\n';
  html = html.slice(0,end) + detail + html.slice(end);
}
writeFileSync(manual, html);
