import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync,
  realpathSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';

// Run the real CLI and report writer in an isolated tree. Only the external
// programs are replaced, so even a regression never builds or touches the checkout.
function fixture(t) {
  const root = realpathSync(mkdtempSync(join(tmpdir(), 'benchmark-test-')));
  t.after(() => rmSync(root, {recursive:true, force:true}));
  mkdirSync(join(root, 'tools'));
  copyFileSync(new URL('./release-budgets.mjs', import.meta.url), join(root,'tools/release-budgets.mjs'));
  writeFileSync(join(root, 'programs.mjs'), `
    import child from 'node:child_process';
    import {syncBuiltinESMExports} from 'node:module';
    import {mkdirSync, renameSync, symlinkSync, writeFileSync} from 'node:fs';
    import {join} from 'node:path';
    child.execFileSync = (command,args) => {
      if (command === 'cargo') {
        writeFileSync('cargo-called', args[0]);
        if (args[0] === 'build' && process.argv.at(-1) === 'replace') {
          const path = join(process.cwd(),'artifacts','benchmarks','replace');
          renameSync(path, path + '-old');
          symlinkSync(join(process.cwd(),'elsewhere'), path, 'junction');
        }
        return JSON.stringify({target_directory:'target'});
      }
      return '';
    };
    child.spawnSync = (_,args) => {
      const out = args.at(-1);
      if (args.at(-2) === 'generate') {
        writeFileSync(join(out,'generate.json'),'{}');
      } else {
        const scenario = join(out,args.at(-2));
        mkdirSync(scenario);
        writeFileSync(join(scenario,'measure.json'),'{}');
        if (args.at(-2) === 'large_plate_field' && process.argv.at(-1) === 'conflict') {
          writeFileSync(join(out,'report.json'),'other run');
        }
      }
      return {status:0, stderr:''};
    };
    syncBuiltinESMExports();
  `);
  const run = label => spawnSync(process.execPath, [
    '--import','./programs.mjs','tools/release-budgets.mjs','--profile','ci','--repeat','1','--label',label,
  ], {cwd:root,encoding:'utf8'});
  const artifacts = join(root,'artifacts');
  return {root,artifacts,benchmarks:join(artifacts,'benchmarks'),run};
}

test('invalid benchmark labels fail before Cargo or artifact creation', t => {
  const {root,artifacts,run} = fixture(t);
  for (const label of ['', '.', '..', '...', 'a.', '../outside', 'x/y', 'x\\y', 'C:run', 'NUL.txt', 'com1']) {
    assert.equal(run(label).status, 2, label);
  }
  assert.ok(!existsSync(artifacts));
  assert.ok(!existsSync(join(root,'cargo-called')));
});

test('reruns and reserved labels preserve existing reports and sibling evidence', t => {
  const {root,artifacts,benchmarks,run} = fixture(t);
  const old = join(benchmarks,'previous');
  mkdirSync(old,{recursive:true});
  const files = [join(artifacts,'capture.png'),join(benchmarks,'notes'),join(old,'report.json')];
  for (const file of files) writeFileSync(file,'keep');
  for (const label of ['.', '..', 'previous', 'notes']) {
    const result = run(label);
    assert.notEqual(result.status,0);
    if (result.status !== 2) assert.match(result.stderr,/already exists/);
    for (const file of files) assert.equal(readFileSync(file,'utf8'),'keep');
  }
  assert.ok(!existsSync(join(root,'cargo-called')));
});

test('a linked artifact root, benchmark root or child cannot redirect the run', t => {
  for (const path of ['artifacts','artifacts/benchmarks','artifacts/benchmarks/run']) {
    const {root,run} = fixture(t);
    const outside = join(root,'elsewhere');
    mkdirSync(outside);
    writeFileSync(join(outside,'notes'),'keep');
    mkdirSync(join(root,path,'..'),{recursive:true});
    symlinkSync(outside,join(root,path),'junction');
    assert.notEqual(run('run').status,0);
    assert.deepEqual(readdirSync(outside),['notes']);
    assert.ok(!existsSync(join(root,'cargo-called')));
  }
});

test('each CI target writes its report in the uploaded benchmark directory', t => {
  const {benchmarks,run} = fixture(t);
  for (const label of ['ci-macos-arm64','ci-windows-x64','ci-linux-x64','2026-12-13','trial-v1.2']) {
    const result = run(label);
    assert.equal(result.status,0,result.stderr);
    const report = join(benchmarks,label,'report.json');
    assert.equal(result.stdout.trim(),report);
    const data = JSON.parse(readFileSync(report));
    assert.equal(data.profile,'ci');
    assert.equal(Object.keys(data.scenarios).length,5);
    assert.ok(Object.values(data.scenarios).every(runs => runs.length === 1));
  }
});

test('the run directory is checked again after Cargo finishes', t => {
  const {root,run} = fixture(t);
  const outside = join(root,'elsewhere');
  mkdirSync(outside);
  const result = run('replace');
  assert.match(result.stderr,/Benchmark directory changed/);
  assert.deepEqual(readdirSync(outside),[]);
});

test('report publication cannot replace a file created while measuring', t => {
  const {benchmarks,run} = fixture(t);
  const result = run('conflict');
  assert.match(result.stderr,/EEXIST/);
  assert.equal(readFileSync(join(benchmarks,'conflict','report.json'),'utf8'),'other run');
});
